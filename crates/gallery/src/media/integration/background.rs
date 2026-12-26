use super::*;

#[sqlx::test]
async fn concurrent_workers_claim_one_job_only(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    let id = g.id("2.jpg").await?;
    preview(&g.state, id, 1, Variant::Grid).await?;
    let (first, second) = tokio::try_join!(next(&g.state), next(&g.state))?;
    assert_ne!(first, second);
    let attempts: i16 = sqlx::query_scalar("SELECT attempts FROM previews WHERE media_id=$1")
        .bind(id)
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(attempts, 1);
    Ok(())
}

#[sqlx::test]
async fn requested_preview_overtakes_background_jobs(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let id = g.id("2.jpg").await?;
    let background: i64 = sqlx::query_scalar("SELECT count(*) FROM previews WHERE media_id<>$1")
        .bind(id)
        .fetch_one(&g.state.db)
        .await?;
    assert!(background > 0);
    preview(&g.state, id, 1, Variant::Grid).await?;
    assert!(next(&g.state).await?);
    let attempted: Vec<i64> = sqlx::query_scalar("SELECT media_id FROM previews WHERE attempts>0")
        .fetch_all(&g.state.db)
        .await?;
    assert_eq!(attempted, vec![id]);
    Ok(())
}

#[sqlx::test]
async fn background_backfill_queues_missing_grid_thumbnails_in_batches(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    let pending: i64 = sqlx::query_scalar("SELECT count(*) FROM previews")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(pending, 0);
    assert!(backfill(&g.state).await?);
    let (grids, posters, complete): (i64, i64, bool) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM previews WHERE variant='grid'),
                (SELECT count(*) FROM previews WHERE variant='video-start'),
                (SELECT complete FROM preview_backfill WHERE singleton)",
    )
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!((grids, posters, complete), (3, 1, true));
    assert!(!backfill(&g.state).await?);
    Ok(())
}

#[sqlx::test]
async fn background_backfill_skips_current_cache_and_failed_jobs(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    let cached = g.id("2.jpg").await?;
    let failed = g.id("10.jpg").await?;
    let remaining = g.id("50%_off.jpg").await?;
    record_cache(&g, cached, Variant::Grid, "1.webp").await?;
    sqlx::query(
        "INSERT INTO previews(media_id,version,variant,attempts,error) VALUES($1,1,'grid',3,'broken')",
    )
    .bind(failed)
    .execute(&g.state.db)
    .await?;
    sqlx::query("UPDATE preview_backfill SET cursor=0,complete=false WHERE singleton")
        .execute(&g.state.db)
        .await?;
    assert!(backfill(&g.state).await?);
    let grid_ids: Vec<i64> = sqlx::query_scalar(
        "SELECT media_id FROM previews WHERE variant='grid' AND media_id<>$1 ORDER BY media_id",
    )
    .bind(failed)
    .fetch_all(&g.state.db)
    .await?;
    assert_eq!(grid_ids, vec![remaining]);
    let attempts: i16 = sqlx::query_scalar("SELECT attempts FROM previews WHERE media_id=$1")
        .bind(failed)
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(attempts, 3);
    Ok(())
}

#[sqlx::test]
async fn clearing_grid_cache_restarts_background_thumbnail_backfill(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    while backfill(&g.state).await? {}
    let complete: bool =
        sqlx::query_scalar("SELECT complete FROM preview_backfill WHERE singleton")
            .fetch_one(&g.state.db)
            .await?;
    assert!(complete);

    assert_eq!(
        g.post("/api/preview-settings/clear-cache", json!("grid"))
            .await?
            .status(),
        202
    );
    let (cursor, complete): (i64, bool) =
        sqlx::query_as("SELECT cursor,complete FROM preview_backfill WHERE singleton")
            .fetch_one(&g.state.db)
            .await?;
    assert_eq!((cursor, complete), (0, false));
    assert_eq!(g.get("/api/preview-settings").await?["persistent_bytes"], 0);

    assert!(backfill(&g.state).await?);
    let queued: i64 =
        sqlx::query_scalar("SELECT count(*) FROM previews WHERE variant IN ('grid','video-start')")
            .fetch_one(&g.state.db)
            .await?;
    assert_eq!(queued, 4);
    Ok(())
}

#[sqlx::test]
async fn warming_an_album_queues_its_large_photo_previews(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    let album = g.album().await?;
    let photos: Vec<i64> = sqlx::query_scalar(
        "SELECT r.media_id FROM media_tags r
         JOIN media m ON m.id=r.media_id
         WHERE r.tag_id=$1 AND m.available AND m.kind='image'
         ORDER BY r.media_id",
    )
    .bind(album)
    .fetch_all(&g.state.db)
    .await?;
    assert_eq!(photos.len(), 2);

    let response = g
        .post(&format!("/api/albums/{album}/previews"), json!({}))
        .await?;
    assert_eq!(response.status(), 200);
    assert_eq!(decode(response).await?["queued"], 2);
    let queued: Vec<(i64, i16)> = sqlx::query_as(
        "SELECT media_id,priority FROM previews WHERE variant='large' ORDER BY media_id",
    )
    .fetch_all(&g.state.db)
    .await?;
    let expected: Vec<(i64, i16)> = photos.iter().map(|id| (*id, 5)).collect();
    assert_eq!(queued, expected);

    let repeat = decode(
        g.post(&format!("/api/albums/{album}/previews"), json!({}))
            .await?,
    )
    .await?;
    assert_eq!(repeat["queued"], 0);

    // Current cached previews are skipped and the failed job is left to Retry.
    let (first, second) = (photos[0], photos[1]);
    record_cache(&g, first, Variant::Large, "1.webp").await?;
    sqlx::query("DELETE FROM previews WHERE variant='large'")
        .execute(&g.state.db)
        .await?;
    sqlx::query(
        "INSERT INTO previews(media_id,version,variant,attempts,error) VALUES($1,1,'large',3,'broken')",
    )
    .bind(second)
    .execute(&g.state.db)
    .await?;
    let retried = decode(
        g.post(&format!("/api/albums/{album}/previews"), json!({}))
            .await?,
    )
    .await?;
    assert_eq!(retried["queued"], 0);
    let first_jobs: i64 =
        sqlx::query_scalar("SELECT count(*) FROM previews WHERE media_id=$1 AND variant='large'")
            .bind(first)
            .fetch_one(&g.state.db)
            .await?;
    assert_eq!(first_jobs, 0);
    let (attempts, priority): (i16, i16) = sqlx::query_as(
        "SELECT attempts,priority FROM previews WHERE media_id=$1 AND variant='large'",
    )
    .bind(second)
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!((attempts, priority), (3, 0));

    let person: i64 = sqlx::query_scalar("SELECT id FROM tags WHERE namespace='person' LIMIT 1")
        .fetch_one(&g.state.db)
        .await?;
    let response = g
        .post(&format!("/api/albums/{person}/previews"), json!({}))
        .await?;
    assert_eq!(response.status(), 404);
    assert_eq!(decode(response).await?["code"], "not_found");
    Ok(())
}

#[sqlx::test]
async fn backfill_handles_missing_progress_empty_and_full_batches(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    sqlx::query("DELETE FROM preview_backfill")
        .execute(&g.state.db)
        .await?;
    assert!(!backfill(&g.state).await?);

    sqlx::query("INSERT INTO preview_backfill(cursor,complete) VALUES(999999,false)")
        .execute(&g.state.db)
        .await?;
    assert!(!backfill(&g.state).await?);
    let progress: (i64, bool) = sqlx::query_as("SELECT cursor,complete FROM preview_backfill")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(progress, (0, true));

    sqlx::query("UPDATE preview_backfill SET cursor=0,complete=false")
        .execute(&g.state.db)
        .await?;
    sqlx::query(
        "INSERT INTO media(path,name,kind,size,modified_ns,filename_order,last_scan)
         SELECT 'bulk/'||n||'.jpg','bulk'||n||'.jpg','image',1,1,decode('00','hex'),1
         FROM generate_series(1,300) n",
    )
    .execute(&g.state.db)
    .await?;
    let expected_cursor: i64 =
        sqlx::query_scalar("SELECT id FROM media WHERE available ORDER BY id OFFSET 255 LIMIT 1")
            .fetch_one(&g.state.db)
            .await?;
    assert!(backfill(&g.state).await?);
    let progress: (i64, bool) = sqlx::query_as("SELECT cursor,complete FROM preview_backfill")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(progress, (expected_cursor, false));
    let queued: i64 = sqlx::query_scalar("SELECT count(*) FROM previews WHERE media_id<=$1")
        .bind(expected_cursor)
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(queued, 256);

    assert!(backfill(&g.state).await?);
    let progress: (i64, bool) = sqlx::query_as("SELECT cursor,complete FROM preview_backfill")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(progress, (0, true));
    assert!(!backfill(&g.state).await?);
    Ok(())
}

#[sqlx::test]
async fn worker_cycle_reports_delays_for_jobs_backfill_and_failures(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    assert_eq!(work_delay(&g.state).await, Duration::ZERO);
    sqlx::query("DELETE FROM previews")
        .execute(&g.state.db)
        .await?;
    sqlx::query("UPDATE preview_backfill SET complete=true")
        .execute(&g.state.db)
        .await?;
    assert_eq!(work_delay(&g.state).await, Duration::from_secs(2));

    let id = g.id("2.jpg").await?;
    preview(&g.state, id, 1, Variant::Grid).await?;
    assert_eq!(work_delay(&g.state).await, Duration::ZERO);

    sqlx::query("DELETE FROM previews")
        .execute(&g.state.db)
        .await?;
    sqlx::query("DELETE FROM preview_profiles WHERE name='grid'")
        .execute(&g.state.db)
        .await?;
    assert_eq!(work_delay(&g.state).await, Duration::from_secs(4));

    g.state.db.close().await;
    assert_eq!(work_delay(&g.state).await, Duration::from_secs(4));
    Ok(())
}
