mod auth;
mod catalog;
mod filename;
mod http;
mod media;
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
    scan_excludes: Vec<String>,
    workers: usize,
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
    let state = State {
        db,
        mounts: scan::MountCache::default(),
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
            scan_excludes: parse_scan_excludes(&read("GALLERY_SCAN_EXCLUDES").unwrap_or_default())?,
            workers: setting("GALLERY_WORKERS", "2")
                .parse::<usize>()?
                .clamp(1, 16),
        }),
    };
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

fn parse_secure_cookie(value: &str) -> Result<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" => Ok(true),
        "false" | "0" => Ok(false),
        _ => anyhow::bail!("GALLERY_SECURE_COOKIE must be true, false, 1, or 0"),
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

#[cfg(all(test, feature = "postgres-tests"))]
#[path = "startup/integration.rs"]
mod startup_integration;
