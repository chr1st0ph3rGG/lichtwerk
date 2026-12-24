use super::start;
use crate::scan::integration::Gallery;
use anyhow::Result;
use sqlx::{ConnectOptions, PgPool};
use std::{collections::BTreeMap, env::VarError, time::Duration};

struct Config(BTreeMap<&'static str, String>);

impl Config {
    fn new(db: &PgPool) -> Self {
        Self(BTreeMap::from([
            (
                "DATABASE_URL",
                db.connect_options().to_url_lossy().to_string(),
            ),
            ("GALLERY_ADMIN_PASSWORD", "test-password".into()),
            ("GALLERY_BIND", "127.0.0.1:0".into()),
            ("GALLERY_SCAN_SECONDS", "0".into()),
        ]))
    }

    async fn run(&self, role: &str) -> Result<()> {
        start(role, |key| {
            self.0.get(key).cloned().ok_or(VarError::NotPresent)
        })
        .await
    }

    async fn assert_error(&self, role: &str, expected: &str) {
        let error = self.run(role).await.expect_err("startup must fail");
        assert!(format!("{error:#}").contains(expected), "{error:#}");
    }
}

#[sqlx::test]
async fn startup_rejects_missing_or_inconsistent_configuration(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let mut config = Config::new(&g.state.db);
    config.0.insert("GALLERY_CACHE_MIB", u64::MAX.to_string());
    config
        .assert_error("worker", "GALLERY_CACHE_MIB is too large")
        .await;
    config.0.remove("GALLERY_CACHE_MIB");
    for name in [
        "GALLERY_CACHE_MIB",
        "GALLERY_SCAN_SECONDS",
        "GALLERY_SCAN_PLUGINS_ONLY",
        "GALLERY_SECURE_COOKIE",
        "GALLERY_PREVIEW_GRID_FORMAT",
        "GALLERY_PREVIEW_GRID_QUALITY",
        "GALLERY_PREVIEW_LARGE_FORMAT",
        "GALLERY_PREVIEW_LARGE_QUALITY",
    ] {
        config.0.insert(name, "invalid".into());
        config.assert_error("worker", name).await;
        config.0.remove(name);
    }
    config
        .assert_error("unknown", "Unknown service unknown")
        .await;
    config.0.remove("DATABASE_URL");
    config
        .assert_error("worker", "GALLERY_DB_PASSWORD is required")
        .await;
    Ok(())
}

#[sqlx::test]
async fn startup_clears_sessions_when_web_starts(db: PgPool) -> Result<()> {
    sqlx::query("INSERT INTO sessions(token,expires_at) VALUES($1,now()+interval '7 days')")
        .bind(vec![1u8; 32])
        .execute(&db)
        .await?;
    let config = Config::new(&db);
    let server = tokio::spawn(async move { config.run("web").await });
    let verify = async {
        loop {
            let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM sessions")
                .fetch_one(&db)
                .await?;
            if remaining == 0 {
                return Ok::<_, sqlx::Error>(());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let result = tokio::time::timeout(Duration::from_secs(10), verify).await;
    server.abort();
    let _ = server.await;
    result??;
    Ok(())
}

#[sqlx::test]
async fn startup_applies_preview_environment_overrides(db: PgPool) -> Result<()> {
    let mut config = Config::new(&db);
    config
        .0
        .insert("GALLERY_PREVIEW_GRID_FORMAT", "jpeg".into());
    config.0.insert("GALLERY_PREVIEW_GRID_QUALITY", "72".into());
    config
        .0
        .insert("GALLERY_PREVIEW_LARGE_FORMAT", "avif".into());
    config
        .0
        .insert("GALLERY_PREVIEW_LARGE_QUALITY", "65".into());
    let server = tokio::spawn(async move { config.run("web").await });
    let verify = async {
        loop {
            let grid: Option<(String, i16)> =
                sqlx::query_as("SELECT format,quality FROM preview_profiles WHERE name='grid'")
                    .fetch_optional(&db)
                    .await?;
            let large: Option<(String, i16)> =
                sqlx::query_as("SELECT format,quality FROM preview_profiles WHERE name='large'")
                    .fetch_optional(&db)
                    .await?;
            if grid == Some(("jpeg".into(), 72)) && large == Some(("avif".into(), 65)) {
                return Ok::<_, sqlx::Error>(());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let result = tokio::time::timeout(Duration::from_secs(10), verify).await;
    server.abort();
    let _ = server.await;
    result??;
    Ok(())
}

#[sqlx::test]
async fn startup_runs_web_until_cancelled(db: PgPool) -> Result<()> {
    let mut config = Config::new(&db);
    // Binding to port zero avoids port conflicts with parallel tests.
    for password in [None, Some(""), Some("x")] {
        if let Some(password) = password {
            config.0.insert("GALLERY_ADMIN_PASSWORD", password.into());
        } else {
            config.0.remove("GALLERY_ADMIN_PASSWORD");
        }
        let result = tokio::time::timeout(Duration::from_secs(2), config.run("web")).await;
        assert!(result.is_err(), "web exited early: {result:?}");
    }
    Ok(())
}

#[sqlx::test]
async fn startup_runs_indexer_and_preview_worker(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let mut config = Config::new(&g.state.db);
    config.0.insert(
        "GALLERY_SOURCE",
        g.state.settings.source.display().to_string(),
    );
    config.0.insert(
        "GALLERY_CACHE",
        g.state.settings.cache.display().to_string(),
    );
    config.0.insert("GALLERY_SCAN_SECONDS", "1".into());
    sqlx::query("UPDATE scans SET finished_at=now()-interval '5 seconds'")
        .execute(&g.state.db)
        .await?;
    let initial: i64 = sqlx::query_scalar("SELECT max(id) FROM scans")
        .fetch_one(&g.state.db)
        .await?;
    let verify = async {
        loop {
            let scanned: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM scans WHERE id>$1 AND state='done')",
            )
            .bind(initial)
            .fetch_one(&g.state.db)
            .await?;
            let attempted: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM previews WHERE attempts>0)")
                    .fetch_one(&g.state.db)
                    .await?;
            if scanned && attempted {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    };
    tokio::select! {
        result = config.run("indexer") => anyhow::bail!("indexer exited: {result:?}"),
        result = config.run("worker") => anyhow::bail!("worker exited: {result:?}"),
        result = tokio::time::timeout(Duration::from_secs(15), verify) => result?,
    }
}
