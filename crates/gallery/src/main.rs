mod catalog;
mod filename;
mod http;
mod media;
mod scan;
mod tag_media;

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::{env, path::PathBuf, sync::Arc, time::Duration};

#[derive(Clone)]
struct State {
    db: PgPool,
    settings: Arc<Settings>,
}

struct Settings {
    source: PathBuf,
    source_id: String,
    cache: PathBuf,
    cache_bytes: u64,
    web: PathBuf,
    password: [u8; 32],
    secure_cookie: bool,
    scan_interval: Duration,
    tag_script: Option<PathBuf>,
    scan_plugins_config: Option<PathBuf>,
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
    let password = setting("GALLERY_ADMIN_PASSWORD", "");
    if role == "web" {
        ensure!(
            password.len() >= 12,
            "GALLERY_ADMIN_PASSWORD must contain at least 12 characters"
        );
    }
    let source_id = read("GALLERY_SOURCE_ID")
        .context("GALLERY_SOURCE_ID is required")?
        .trim()
        .to_owned();
    ensure!(!source_id.trim().is_empty(), "GALLERY_SOURCE_ID is empty");
    let existing: Option<String> = sqlx::query_scalar("SELECT identifier FROM source_identity")
        .fetch_optional(&db)
        .await?;
    ensure!(
        existing.is_none_or(|value| value == source_id),
        "GALLERY_SOURCE_ID does not match the catalog source"
    );
    let state = State {
        db,
        settings: Arc::new(Settings {
            source: setting("GALLERY_SOURCE", "/media/originals").into(),
            source_id,
            cache: setting("GALLERY_CACHE", "/var/cache/gallery").into(),
            cache_bytes: setting("GALLERY_CACHE_MIB", "20480")
                .parse::<u64>()?
                .checked_mul(1024 * 1024)
                .context("Cache limit is too large")?,
            web: setting("GALLERY_WEB", "/app/web").into(),
            password: Sha256::digest(password.as_bytes()).into(),
            secure_cookie: setting("GALLERY_SECURE_COOKIE", "false").parse()?,
            scan_interval: Duration::from_secs(setting("GALLERY_SCAN_SECONDS", "21600").parse()?),
            tag_script: read("GALLERY_TAG_SCRIPT")
                .ok()
                .filter(|value| !value.is_empty())
                .map(PathBuf::from),
            scan_plugins_config: read("GALLERY_SCAN_PLUGINS_CONFIG")
                .ok()
                .filter(|value| !value.is_empty())
                .map(PathBuf::from),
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

#[cfg(all(test, feature = "postgres-tests"))]
#[path = "startup/integration.rs"]
mod startup_integration;
