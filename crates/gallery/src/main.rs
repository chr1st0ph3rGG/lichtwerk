mod auth;
mod catalog;
mod counters;
mod filename;
mod http;
mod media;
mod performance;
mod scan;
mod tag_media;

use anyhow::{Context, Result, ensure};
use argon2::password_hash::PasswordHashString;
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::{env, path::PathBuf, sync::Arc, time::Duration};

#[derive(Clone)]
struct State {
    db: PgPool,
    settings: Arc<Settings>,
    mounts: scan::MountCache,
    login: auth::LoginLimiter,
}

struct Settings {
    source: PathBuf,
    #[cfg(test)]
    mountinfo: Option<PathBuf>,
    cache: PathBuf,
    cache_bytes: u64,
    web: PathBuf,
    password: Option<PasswordHashString>,
    secure_cookie: bool,
    scan_interval: Duration,
    tag_script: Option<PathBuf>,
    scan_plugins_config: Option<PathBuf>,
    scan_plugins_only: bool,
    scan_excludes: Vec<String>,
    trusted_proxies: Vec<auth::TrustedNetwork>,
    preview_overrides: media::profiles::EnvOverrides,
    workers: usize,
}

// Shared test fixtures live beside the struct definitions, so a new Settings
// field is updated in the production builder and the test base in one file.
#[cfg(test)]
pub(crate) fn test_settings() -> Settings {
    Settings {
        source: PathBuf::from("/tmp/source"),
        mountinfo: None,
        cache: PathBuf::from("/tmp/cache"),
        cache_bytes: 0,
        web: PathBuf::from("/tmp/web"),
        password: None,
        secure_cookie: false,
        scan_interval: Duration::ZERO,
        tag_script: None,
        scan_plugins_config: None,
        scan_plugins_only: false,
        scan_excludes: Vec::new(),
        trusted_proxies: Vec::new(),
        preview_overrides: Default::default(),
        workers: 1,
    }
}

#[cfg(test)]
pub(crate) fn test_state(settings: Settings) -> State {
    let db = PgPoolOptions::new()
        .connect_lazy("postgres://gallery@127.0.0.1/gallery")
        .expect("database URL");
    State {
        db,
        settings: Arc::new(settings),
        mounts: Default::default(),
        login: Default::default(),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    let role = env::args().nth(1).unwrap_or_else(|| "web".into());
    start(&role, |name| env::var(name)).await
}

async fn start(role: &str, read: impl Fn(&str) -> Result<String, env::VarError>) -> Result<()> {
    let setting = |name, fallback: &str| read(name).unwrap_or_else(|_| fallback.into());
    let pool = PgPoolOptions::new().max_connections(12);
    let db = match read("DATABASE_URL") {
        Ok(database) => pool.connect(&database).await?,
        Err(_) => {
            pool.connect_with(
                PgConnectOptions::new()
                    .host(&setting("GALLERY_DB_HOST", "db"))
                    .database("gallery")
                    .username("gallery")
                    .password(
                        &read("GALLERY_DB_PASSWORD").context("GALLERY_DB_PASSWORD is required")?,
                    ),
            )
            .await?
        }
    };
    sqlx::migrate!().run(&db).await?;
    let password = match read("GALLERY_ADMIN_PASSWORD") {
        Ok(value) if !value.is_empty() => Some(auth::hash_password(&value)?),
        Ok(_) | Err(env::VarError::NotPresent) => None,
        Err(error) => return Err(error).context("Could not read GALLERY_ADMIN_PASSWORD"),
    };
    if role == "web" {
        // The admin password hash is recreated on every start, so a persisted
        // session cannot be tied to it across restarts. Clear sessions so a
        // changed or removed password cannot keep old cookies valid.
        sqlx::query("DELETE FROM sessions").execute(&db).await?;
    }
    let state = State {
        db,
        mounts: scan::MountCache::default(),
        login: auth::LoginLimiter::default(),
        settings: Arc::new(Settings {
            source: setting("GALLERY_SOURCE", "/media/originals").into(),
            #[cfg(test)]
            mountinfo: None,
            cache: setting("GALLERY_CACHE", "/var/cache/gallery").into(),
            cache_bytes: setting("GALLERY_CACHE_MIB", "20480")
                .parse::<u64>()
                .context("GALLERY_CACHE_MIB must be a non-negative integer in MiB")?
                .checked_mul(1024 * 1024)
                .context("GALLERY_CACHE_MIB is too large")?,
            web: setting("GALLERY_WEB", "/app/web").into(),
            password,
            secure_cookie: parse_secure_cookie(&setting("GALLERY_SECURE_COOKIE", "false"))?,
            scan_interval: Duration::from_secs(
                setting("GALLERY_SCAN_SECONDS", "21600")
                    .parse()
                    .context("GALLERY_SCAN_SECONDS must be a non-negative integer in seconds")?,
            ),
            tag_script: read("GALLERY_TAG_SCRIPT")
                .ok()
                .filter(|value| !value.is_empty())
                .map(PathBuf::from),
            scan_plugins_config: read("GALLERY_SCAN_PLUGINS_CONFIG")
                .ok()
                .filter(|value| !value.is_empty())
                .map(PathBuf::from),
            scan_plugins_only: parse_bool(
                "GALLERY_SCAN_PLUGINS_ONLY",
                &setting("GALLERY_SCAN_PLUGINS_ONLY", "false"),
            )?,
            scan_excludes: parse_scan_excludes(&read("GALLERY_SCAN_EXCLUDES").unwrap_or_default())?,
            trusted_proxies: env_value(&read, "GALLERY_TRUSTED_PROXIES")?
                .map(|value| auth::parse_trusted_proxies(&value))
                .transpose()?
                .unwrap_or_default(),
            preview_overrides: parse_preview_overrides(&read)?,
            workers: setting("GALLERY_WORKERS", "2")
                .parse::<usize>()?
                .clamp(1, 16),
        }),
    };
    media::profiles::apply_env(&state).await?;
    match role {
        "web" => http::run(state, &setting("GALLERY_BIND", "0.0.0.0:3000")).await,
        "indexer" => scan::run(state).await,
        "worker" => media::run(state).await,
        _ => anyhow::bail!("Unknown service {role}"),
    }
}

fn parse_scan_excludes(value: &str) -> Result<Vec<String>> {
    let mut excludes = scan::default_excludes();
    for name in value
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        ensure!(
            name != "." && name != ".." && !name.contains(['/', '\0']),
            "GALLERY_SCAN_EXCLUDES must list directory names separated by commas"
        );
        if !excludes.iter().any(|existing| existing == name) {
            excludes.push(name.to_owned());
        }
    }
    Ok(excludes)
}

fn env_value(
    read: &impl Fn(&str) -> std::result::Result<String, env::VarError>,
    name: &str,
) -> Result<Option<String>> {
    match read(name) {
        Ok(value) if !value.trim().is_empty() => Ok(Some(value)),
        Ok(_) | Err(env::VarError::NotPresent) => Ok(None),
        Err(error) => Err(error).with_context(|| format!("Could not read {name}")),
    }
}

fn parse_preview_overrides(
    read: &impl Fn(&str) -> std::result::Result<String, env::VarError>,
) -> Result<media::profiles::EnvOverrides> {
    use media::profiles::{
        EnvOverrides, FieldOverrides, Format, GRID_FORMAT_ENV, GRID_QUALITY_ENV, LARGE_FORMAT_ENV,
        LARGE_QUALITY_ENV,
    };
    let format_env = |name: &str| -> Result<Option<Format>> {
        env_value(read, name)?
            .map(|value| {
                value
                    .trim()
                    .parse::<Format>()
                    .map_err(|()| anyhow::anyhow!("{name} must be jpeg, webp, or avif"))
            })
            .transpose()
    };
    let quality_env = |name: &str| -> Result<Option<i16>> {
        env_value(read, name)?
            .map(|value| {
                value
                    .trim()
                    .parse::<i16>()
                    .ok()
                    .filter(|quality| (1..=100).contains(quality))
                    .ok_or_else(|| anyhow::anyhow!("{name} must be an integer from 1 to 100"))
            })
            .transpose()
    };
    let large_format = format_env(LARGE_FORMAT_ENV)?;
    ensure!(
        large_format != Some(Format::Jpeg),
        "{LARGE_FORMAT_ENV} must be webp or avif"
    );
    Ok(EnvOverrides {
        grid: FieldOverrides {
            format: format_env(GRID_FORMAT_ENV)?,
            quality: quality_env(GRID_QUALITY_ENV)?,
        },
        large: FieldOverrides {
            format: large_format,
            quality: quality_env(LARGE_QUALITY_ENV)?,
        },
    })
}

fn parse_secure_cookie(value: &str) -> Result<bool> {
    parse_bool("GALLERY_SECURE_COOKIE", value)
}

fn parse_bool(name: &str, value: &str) -> Result<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" => Ok(true),
        "false" | "0" => Ok(false),
        _ => anyhow::bail!("{name} must be true, false, 1, or 0"),
    }
}

#[cfg(test)]
#[test]
fn secure_cookie_accepts_case_insensitive_booleans_and_numeric_aliases() -> Result<()> {
    for (input, expected) in [("True", true), ("1", true), ("FALSE", false), ("0", false)] {
        assert_eq!(parse_secure_cookie(input)?, expected);
    }
    let error = parse_secure_cookie("yes").expect_err("invalid boolean");
    assert!(error.to_string().contains("GALLERY_SECURE_COOKIE"));
    Ok(())
}

#[cfg(test)]
#[test]
fn scan_plugins_only_accepts_case_insensitive_booleans_and_numeric_aliases() -> Result<()> {
    for (input, expected) in [("True", true), ("1", true), ("FALSE", false), ("0", false)] {
        assert_eq!(parse_bool("GALLERY_SCAN_PLUGINS_ONLY", input)?, expected);
    }
    let error = parse_bool("GALLERY_SCAN_PLUGINS_ONLY", "yes").expect_err("invalid boolean");
    assert!(error.to_string().contains("GALLERY_SCAN_PLUGINS_ONLY"));
    Ok(())
}

#[cfg(test)]
#[test]
fn skips_configured_directory_names_and_rejects_paths() -> Result<()> {
    let excludes = parse_scan_excludes(" @eaDir , Private ,, ")?;
    assert!(excludes.contains(&"lost+found".to_owned()));
    assert!(excludes.contains(&"@eaDir".to_owned()));
    assert!(excludes.contains(&"Private".to_owned()));
    assert!(!excludes.iter().any(|name| name.is_empty()));
    let error = parse_scan_excludes("Private/sub").expect_err("path exclude");
    assert!(error.to_string().contains("GALLERY_SCAN_EXCLUDES"));
    Ok(())
}

#[cfg(test)]
#[test]
fn preview_env_parses_supported_overrides_and_rejects_invalid_values() -> Result<()> {
    use media::profiles::{
        Format, GRID_FORMAT_ENV, GRID_QUALITY_ENV, LARGE_FORMAT_ENV, LARGE_QUALITY_ENV,
    };
    let values = |name: &str| -> Result<String, env::VarError> {
        match name {
            GRID_FORMAT_ENV => Ok(" JPEG ".into()),
            GRID_QUALITY_ENV => Ok("85".into()),
            LARGE_FORMAT_ENV => Ok("avif".into()),
            LARGE_QUALITY_ENV => Ok("75".into()),
            _ => Err(env::VarError::NotPresent),
        }
    };
    let overrides = parse_preview_overrides(&values)?;
    assert_eq!(overrides.grid.format, Some(Format::Jpeg));
    assert_eq!(overrides.grid.quality, Some(85));
    assert_eq!(overrides.large.format, Some(Format::Avif));
    assert_eq!(overrides.large.quality, Some(75));
    let empty = |_: &str| Ok(String::new());
    let none = parse_preview_overrides(&empty)?;
    assert_eq!(none.grid.format, None);
    assert_eq!(none.large.quality, None);
    for (name, value) in [
        (GRID_FORMAT_ENV, "gif"),
        (GRID_QUALITY_ENV, "0"),
        (LARGE_FORMAT_ENV, "jpeg"),
        (LARGE_QUALITY_ENV, "101"),
    ] {
        let invalid = |key: &str| {
            Ok(if key == name {
                value.into()
            } else {
                String::new()
            })
        };
        let error = parse_preview_overrides(&invalid).expect_err("invalid preview env");
        assert!(error.to_string().contains(name), "{error}");
    }
    let unreadable = |_: &str| Err(env::VarError::NotUnicode(std::ffi::OsString::from("bad")));
    let error = parse_preview_overrides(&unreadable).expect_err("unreadable preview env");
    assert!(error.to_string().contains("Could not read"), "{error}");
    Ok(())
}

#[cfg(all(test, feature = "postgres-tests"))]
#[path = "startup/integration.rs"]
mod startup_integration;
