use super::*;

#[derive(Clone, Default)]
struct CapturedLogs(Arc<std::sync::Mutex<Vec<u8>>>);

impl CapturedLogs {
    fn contents(&self) -> String {
        String::from_utf8(self.0.lock().expect("captured logs").clone()).expect("utf-8 logs")
    }
}

impl std::io::Write for CapturedLogs {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .expect("captured logs")
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[sqlx::test]
async fn indexer_logs_tick_failures_and_keeps_running(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    g.state.db.close().await;
    let logs = CapturedLogs::default();
    let writer = logs.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let result = tokio::time::timeout(
        Duration::from_millis(100),
        super::super::run(g.state.clone()),
    )
    .await;
    assert!(result.is_err(), "indexer loop should outlive a failed tick");
    let output = logs.contents();
    assert!(output.contains("ERROR"), "{output}");
    assert!(output.contains("Indexer"), "{output}");
    Ok(())
}

#[sqlx::test]
async fn tick_skips_when_the_scan_advisory_lock_is_held(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let id = queue(&g.state.db).await?;
    let mut holder = g.state.db.acquire().await?;
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(SCAN_LOCK)
        .execute(&mut *holder)
        .await?;
    tick(&g.state).await?;
    let state: String = sqlx::query_scalar("SELECT state FROM scans WHERE id=$1")
        .bind(id)
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(state, "queued");
    sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(SCAN_LOCK)
        .execute(&mut *holder)
        .await?;
    Ok(())
}

#[sqlx::test]
async fn elapsed_interval_queues_and_runs_a_new_scan(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .scan_interval = Duration::from_secs(1);
    let before: (i64, i64) = sqlx::query_as("SELECT count(*), COALESCE(max(id),0) FROM scans")
        .fetch_one(&g.state.db)
        .await?;
    sqlx::query("UPDATE scans SET finished_at=now()-interval '10 seconds'")
        .execute(&g.state.db)
        .await?;
    tick(&g.state).await?;
    let (id, state, files): (i64, String, i64) =
        sqlx::query_as("SELECT id,state,files FROM scans ORDER BY id DESC LIMIT 1")
            .fetch_one(&g.state.db)
            .await?;
    let after: (i64, i64) = sqlx::query_as("SELECT count(*), COALESCE(max(id),0) FROM scans")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(after, (before.0 + 1, id));
    assert!(id > before.1);
    assert_eq!(state, "done");
    assert!(files > 0);
    Ok(())
}

#[sqlx::test]
async fn active_scan_detection_skips_a_fresh_interval(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    sqlx::query("UPDATE scans SET finished_at=now()")
        .execute(&g.state.db)
        .await?;
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .scan_interval = Duration::from_secs(3600);
    let before: (i64, i64) = sqlx::query_as("SELECT count(*), COALESCE(max(id),0) FROM scans")
        .fetch_one(&g.state.db)
        .await?;
    let mut connection = g.state.db.acquire().await?;
    run_scan_if_active(&g.state, &mut connection).await?;
    let after: (i64, i64) = sqlx::query_as("SELECT count(*), COALESCE(max(id),0) FROM scans")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(after, before);
    let active: i64 =
        sqlx::query_scalar("SELECT count(*) FROM scans WHERE state IN ('queued','running')")
            .fetch_one(&g.state.db)
            .await?;
    assert_eq!(active, 0);
    Ok(())
}
