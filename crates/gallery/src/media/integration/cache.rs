use super::*;

#[sqlx::test]
async fn progress_reports_current_missing_and_distinguishes_jobs_from_on_demand_large(
    db: PgPool,
) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    let grid_id = g.id("10.jpg").await?;
    let failed_id = g.id("2.jpg").await?;
    let large_id = g.id("50%_off.jpg").await?;
    let initial = g.get("/api/preview-progress").await?;
    assert_eq!(initial["progress"]["grid"]["total"], 4);
    assert_eq!(initial["progress"]["grid"]["generated"], 0);
    assert_eq!(initial["progress"]["grid"]["missing"], 4);
    assert_eq!(initial["progress"]["grid"]["queued"], 0);
    assert_eq!(initial["progress"]["grid"]["failed"], 0);
    assert_eq!(initial["progress"]["grid"]["percent"], 0.0);
    assert_eq!(initial["progress"]["large"]["total"], 3);
    assert_eq!(initial["progress"]["large"]["missing"], 3);
    assert_eq!(initial["progress"]["large"]["queued"], 0);

    record_cache(&g, grid_id, Variant::Grid, "1.webp").await?;
    record_cache(&g, failed_id, Variant::Grid, "0.webp").await?;
    record_cache(&g, large_id, Variant::Large, "1.webp").await?;
    sqlx::query(
        "INSERT INTO previews(media_id,version,variant,attempts,error)
         VALUES($1,1,'grid',0,NULL),($2,1,'grid',3,'broken'),($3,1,'large',0,NULL)",
    )
    .bind(grid_id)
    .bind(failed_id)
    .bind(large_id)
    .execute(&g.state.db)
    .await?;
    // Jobs and cache rows for an old media version are not current progress.
    sqlx::query("INSERT INTO previews(media_id,version,variant,attempts) VALUES($1,2,'grid',3)")
        .bind(grid_id)
        .execute(&g.state.db)
        .await?;

    let progress = g.get("/api/preview-progress").await?;
    assert_eq!(progress["progress"]["grid"]["generated"], 1);
    assert_eq!(progress["progress"]["grid"]["missing"], 3);
    assert_eq!(progress["progress"]["grid"]["queued"], 1);
    assert_eq!(progress["progress"]["grid"]["failed"], 1);
    assert_eq!(progress["progress"]["grid"]["percent"], 25.0);
    assert_eq!(progress["progress"]["large"]["generated"], 1);
    assert_eq!(progress["progress"]["large"]["missing"], 2);
    assert_eq!(progress["progress"]["large"]["queued"], 1);
    assert_eq!(progress["progress"]["large"]["failed"], 0);
    assert_eq!(progress["large_bytes"], 4);

    let settings = g.get("/api/preview-settings").await?;
    assert_eq!(settings["progress"], progress["progress"]);
    assert_eq!(settings["persistent_bytes"], 8);
    Ok(())
}

#[sqlx::test]
async fn progress_drops_evicted_and_outdated_previews_from_generated_count(
    db: PgPool,
) -> Result<()> {
    let mut g = gallery_with_empty_queue(db).await?;
    generate_photo(&g).await?;
    let photo = g.id("2.jpg").await?;
    let outdated = g.id("10.jpg").await?;
    record_cache(&g, photo, Variant::Grid, "1.webp").await?;
    record_cache(&g, photo, Variant::Large, "1.webp").await?;
    record_cache(&g, outdated, Variant::Grid, "0.webp").await?;
    let before = g.get("/api/preview-progress").await?;
    assert_eq!(before["progress"]["grid"]["generated"], 1);
    assert_eq!(before["progress"]["large"]["generated"], 1);
    assert_eq!(before["persistent_bytes"], 8);
    assert_eq!(before["large_bytes"], 4);

    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .cache_bytes = 0;
    sqlx::query(
        "INSERT INTO cached_previews(media_id,version,variant,bytes,touched)
         VALUES($1,1,'video-middle',4,now()-interval '1 hour')",
    )
    .bind(photo)
    .execute(&g.state.db)
    .await?;
    evict(&g.state).await?;
    let after = g.get("/api/preview-progress").await?;
    assert_eq!(after["progress"]["grid"]["generated"], 1);
    assert_eq!(after["progress"]["large"]["generated"], 0);
    assert_eq!(after["progress"]["large"]["missing"], 3);
    assert_eq!(after["large_bytes"], 0);
    assert_eq!(after["persistent_bytes"], 8);
    Ok(())
}

#[sqlx::test]
async fn clearing_preview_groups_preserves_settings_and_files_from_the_other_group(
    db: PgPool,
) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    generate_photo(&g).await?;
    let photo = g.id("2.jpg").await?;
    let video = g.id("clip.mp4").await?;
    let settings = "/api/preview-settings";
    let clear = "/api/preview-settings/clear-cache";
    let legacy = preview_path(&g.state, photo, 1, Variant::Grid, "");
    let poster = preview_path(&g.state, video, 1, Variant::VideoStart, "1.webp");
    let hover = preview_path(&g.state, video, 1, Variant::VideoMiddle, "1.webp");
    for (path, id, variant, suffix) in [
        (&legacy, photo, Variant::Grid, ""),
        (&poster, video, Variant::VideoStart, "1.webp"),
        (&hover, video, Variant::VideoMiddle, "1.webp"),
    ] {
        write_cached_file(path)?;
        record_cache(&g, id, variant, suffix).await?;
    }

    preview(&g.state, photo, 1, Variant::Large).await?;
    assert!(next(&g.state).await?);
    let old_large = published(&g, photo, Variant::Large, Format::Webp).await?;
    let initial = g.get(settings).await?;
    assert_eq!(initial["persistent_bytes"], 8);
    assert_eq!(initial["large_bytes"], fs::metadata(&old_large)?.len());

    assert_eq!(g.post(clear, json!("large")).await?.status(), 202);
    assert_eq!(g.get(settings).await?["large_bytes"], 0);
    assert!(matches!(
        preview(&g.state, photo, 1, Variant::Large).await?,
        Preview::Pending
    ));
    assert!(next(&g.state).await?);
    let new_large = published(&g, photo, Variant::Large, Format::Webp).await?;
    assert_ne!(new_large, old_large);
    remove_retired_previews(&g.state).await?;
    assert!(!old_large.exists());
    assert!(legacy.exists() && poster.exists() && hover.exists() && new_large.exists());

    assert_eq!(g.post(clear, json!("grid")).await?.status(), 202);
    let after_clear = g.get(settings).await?;
    assert_eq!(after_clear["persistent_bytes"], 0);
    assert_eq!(after_clear["large_bytes"], fs::metadata(&new_large)?.len());
    assert_eq!(after_clear["grid"], initial["grid"]);
    assert_eq!(after_clear["large"], initial["large"]);
    // The volume still contains the legacy file until the worker retires it.
    assert!(legacy.exists());
    assert!(matches!(
        preview(&g.state, photo, 1, Variant::Grid).await?,
        Preview::Pending
    ));
    assert!(next(&g.state).await?);
    let new_grid = published(&g, photo, Variant::Grid, Format::Webp).await?;
    remove_retired_previews(&g.state).await?;
    assert!(!legacy.exists() && !poster.exists() && !hover.exists());
    assert!(new_grid.exists() && new_large.exists());
    Ok(())
}

#[sqlx::test]
async fn eviction_preserves_grid_and_video_posters(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .cache_bytes = 4;
    let id = g.id("2.jpg").await?;
    let old = preview_path(&g.state, id, 1, Variant::VideoMiddle, "");
    let recent = preview_path(&g.state, id, 1, Variant::Large, "1.webp");
    let legacy = preview_path(&g.state, id, 2, Variant::Animated, "");
    let grid = preview_path(&g.state, id, 1, Variant::Grid, "1.webp");
    let poster = preview_path(&g.state, id, 1, Variant::VideoStart, "1.webp");
    assert_eq!(
        legacy.extension().and_then(|value| value.to_str()),
        Some("webp")
    );
    write_cached_file(&legacy)?;
    for (path, variant, suffix) in [
        (&old, Variant::VideoMiddle, ""),
        (&recent, Variant::Large, "1.webp"),
        (&grid, Variant::Grid, "1.webp"),
        (&poster, Variant::VideoStart, "1.webp"),
    ] {
        write_cached_file(path)?;
        record_cache(&g, id, variant, suffix).await?;
    }
    // A stale row whose file is already gone must still count toward eviction.
    sqlx::query(
        "INSERT INTO cached_previews(media_id,version,variant,bytes,touched)
         VALUES($1,2,'large',4,now()-interval '2 hours'),
               ($1,2,'animated',4,now()-interval '3 hours')",
    )
    .bind(id)
    .execute(&g.state.db)
    .await?;
    sqlx::query("UPDATE cached_previews SET touched=now()-interval '1 hour' WHERE media_id=$1 AND version=1 AND variant<>'large'")
        .bind(id).execute(&g.state.db).await?;
    evict(&g.state).await?;
    assert!(!old.exists());
    assert!(!legacy.exists());
    assert!(grid.exists());
    assert!(poster.exists());
    assert_eq!(fs::read(recent)?, b"jpeg");
    let rows: Vec<(i64, Variant)> =
        sqlx::query_as("SELECT version,variant FROM cached_previews ORDER BY variant")
            .fetch_all(&g.state.db)
            .await?;
    assert_eq!(
        rows,
        vec![
            (1, Variant::Grid),
            (1, Variant::Large),
            (1, Variant::VideoStart)
        ]
    );
    Ok(())
}

#[sqlx::test]
async fn cleanup_preserves_fresh_parts_and_published_previews(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    let path = preview_path(&g.state, g.id("2.jpg").await?, 1, Variant::Grid, "1.webp");
    let expired = path.with_extension("expired.part.avif");
    let fresh = path.with_extension("fresh.part.jpg");
    for file in [&path, &expired, &fresh] {
        write_cached_file(file)?;
    }
    for file in [&path, &expired] {
        File::open(file)?.set_times(
            FileTimes::new().set_modified(SystemTime::now() - Duration::from_secs(1800)),
        )?;
    }
    remove_expired_parts(&g.state).await?;
    assert!(!expired.exists());
    assert!(fresh.is_file());
    assert!(path.is_file());
    Ok(())
}
