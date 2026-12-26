use super::*;

#[sqlx::test]
async fn preview_failure_identifies_the_cache_directory(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    let id = g.id("2.jpg").await?;
    let output = preview_path(&g.state, id, 1, Variant::Grid, "");
    let bucket = output.parent().expect("cache bucket");
    fs::create_dir_all(&g.state.settings.cache)?;
    // A file at the bucket path prevents directory creation for any test user.
    fs::write(bucket, b"")?;

    preview(&g.state, id, 1, Variant::Grid).await?;
    assert!(next(&g.state).await?);
    let error: String = sqlx::query_scalar("SELECT error FROM previews WHERE media_id=$1")
        .bind(id)
        .fetch_one(&g.state.db)
        .await?;
    assert!(
        error.starts_with("Could not create preview cache directory"),
        "{error}"
    );
    assert!(
        error.contains(bucket.to_str().expect("UTF-8 test path")),
        "{error}"
    );
    Ok(())
}

#[sqlx::test]
async fn corrupt_media_retries_then_stops(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    let id = g.id("2.jpg").await?;
    // The catalog fixture deliberately contains invalid image bytes.
    preview(&g.state, id, 1, Variant::Grid).await?;
    for attempt in 1..=3 {
        assert!(next(&g.state).await?);
        let (attempts, error, lease_released, delayed): (i16, String, bool, bool) =
            sqlx::query_as("SELECT attempts,error,lease IS NULL,next_at>now() FROM previews WHERE media_id=$1 AND variant='grid'")
                .bind(id)
                .fetch_one(&g.state.db)
                .await?;
        assert_eq!(attempts, attempt);
        assert!(!error.is_empty());
        assert!(lease_released && delayed);
        assert!(!next(&g.state).await?);
        sqlx::query("UPDATE previews SET next_at=now() WHERE media_id=$1")
            .bind(id)
            .execute(&g.state.db)
            .await?;
    }
    assert!(!next(&g.state).await?);
    assert!(matches!(
        preview(&g.state, id, 1, Variant::Grid).await?,
        Preview::Failed
    ));
    let path = preview_path(&g.state, id, 1, Variant::Grid, "");
    assert_eq!(
        fs::read_dir(path.parent().expect("cache bucket"))?.count(),
        0
    );
    Ok(())
}

#[sqlx::test]
async fn publish_failure_consumes_attempts_and_cleans_temporary_files(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    generate_video(&g).await?;
    let id = g.id("clip.mp4").await?;
    preview(&g.state, id, 1, Variant::VideoStart).await?;
    let output = preview_path(&g.state, id, 1, Variant::VideoStart, "1.webp");
    // A directory at the published path makes the atomic rename fail.
    fs::create_dir_all(&output)?;
    let bucket = output.parent().expect("cache bucket");
    for attempt in 1..=3 {
        if attempt > 1 {
            sqlx::query("UPDATE previews SET next_at=now() WHERE media_id=$1")
                .bind(id)
                .execute(&g.state.db)
                .await?;
        }
        assert!(next(&g.state).await?);
        let (attempts, error, lease_released): (i16, Option<String>, bool) = sqlx::query_as(
            "SELECT attempts,error,lease IS NULL FROM previews
             WHERE media_id=$1 AND version=1 AND variant='video-start'",
        )
        .bind(id)
        .fetch_one(&g.state.db)
        .await?;
        assert_eq!(attempts, attempt);
        assert!(
            error
                .as_deref()
                .is_some_and(|message| message.contains("Could not publish preview")),
            "{error:?}"
        );
        assert!(lease_released);
        assert_eq!(fs::read_dir(bucket)?.count(), 1);
    }
    assert!(!next(&g.state).await?);
    assert!(matches!(
        preview(&g.state, id, 1, Variant::VideoStart).await?,
        Preview::Failed
    ));
    Ok(())
}

#[sqlx::test]
async fn commit_failure_removes_the_published_file_and_records_an_attempt(
    db: PgPool,
) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    generate_video(&g).await?;
    let id = g.id("clip.mp4").await?;
    preview(&g.state, id, 1, Variant::VideoStart).await?;
    sqlx::query(
        "CREATE FUNCTION fail_preview_commit() RETURNS trigger AS $$
         BEGIN RAISE EXCEPTION 'simulated commit failure'; END;
         $$ LANGUAGE plpgsql",
    )
    .execute(&g.state.db)
    .await?;
    sqlx::query(
        "CREATE CONSTRAINT TRIGGER fail_preview_commit AFTER DELETE ON previews
         DEFERRABLE INITIALLY DEFERRED FOR EACH ROW
         WHEN (OLD.variant='video-start')
         EXECUTE FUNCTION fail_preview_commit()",
    )
    .execute(&g.state.db)
    .await?;
    let output = preview_path(&g.state, id, 1, Variant::VideoStart, "1.webp");
    assert!(next(&g.state).await?);
    assert!(!output.exists());
    assert_eq!(
        fs::read_dir(output.parent().expect("cache bucket"))?.count(),
        0
    );
    let (attempts, error, lease_released, cached): (i16, Option<String>, bool, bool) =
        sqlx::query_as(
            "SELECT p.attempts,p.error,p.lease IS NULL,
                    EXISTS(SELECT 1 FROM cached_previews c
                           WHERE c.media_id=p.media_id AND c.version=p.version AND c.variant=p.variant)
             FROM previews p
             WHERE p.media_id=$1 AND p.version=1 AND p.variant='video-start'",
        )
        .bind(id)
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(attempts, 1);
    assert!(
        error
            .as_deref()
            .is_some_and(|message| message.contains("Could not publish preview")),
        "{error:?}"
    );
    assert!(lease_released);
    assert!(!cached);
    Ok(())
}

#[sqlx::test]
async fn unavailable_source_leaves_jobs_untouched(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    let id = g.id("2.jpg").await?;
    preview(&g.state, id, 1, Variant::Grid).await?;
    let source = &g.state.settings.source;
    fs::rename(source, source.with_extension("offline"))?;
    assert!(!next(&g.state).await?);
    let (attempts, untouched): (i16, bool) = sqlx::query_as(
        "SELECT attempts, lease IS NULL AND error IS NULL AND next_at<=now() FROM previews WHERE media_id=$1 AND variant='grid'",
    )
    .bind(id)
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(attempts, 0);
    assert!(untouched);
    Ok(())
}

#[sqlx::test]
async fn next_fails_jobs_when_the_preview_profile_is_missing(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    let id = g.id("2.jpg").await?;
    preview(&g.state, id, 1, Variant::Grid).await?;
    sqlx::query("DELETE FROM preview_profiles WHERE name='grid'")
        .execute(&g.state.db)
        .await?;
    assert!(next(&g.state).await?);
    let (attempts, lease_cleared): (i16, bool) = sqlx::query_as(
        "SELECT attempts,lease IS NULL FROM previews WHERE media_id=$1 AND variant='grid'",
    )
    .bind(id)
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(attempts, 1);
    assert!(lease_cleared);
    Ok(())
}

#[sqlx::test]
async fn publish_job_handles_lost_leases_and_stale_revisions(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    generate_photo(&g).await?;
    let id = g.id("2.jpg").await?;
    let profile = profiles::profile(&g.state.db, Variant::Grid.profile()).await?;
    let suffix = profile.file_suffix();
    let output = preview_path(&g.state, id, 1, Variant::Grid, &suffix);
    let temporary = output.with_extension("missing.part.webp");
    let job = Job {
        media_id: id,
        version: 1,
        variant: Variant::Grid,
        attempts: 0,
        path: "Ada/Trip/2.jpg".into(),
        kind: MediaKind::Image,
    };
    publish_job(
        &g.state,
        &job,
        "missing-lease",
        &profile,
        &suffix,
        &output,
        &temporary,
    )
    .await?;
    assert!(!temporary.exists());
    let queued: i64 =
        sqlx::query_scalar("SELECT count(*) FROM previews WHERE media_id=$1 AND variant='grid'")
            .bind(id)
            .fetch_one(&g.state.db)
            .await?;
    assert_eq!(queued, 0);

    preview(&g.state, id, 1, Variant::Grid).await?;
    sqlx::query("UPDATE previews SET lease='test-lease' WHERE media_id=$1 AND variant='grid'")
        .bind(id)
        .execute(&g.state.db)
        .await?;
    let stale = profiles::Profile {
        format: profile.format,
        quality: profile.quality,
        revision: profile.revision + 1,
    };
    let suffix = stale.file_suffix();
    let output = preview_path(&g.state, id, 1, Variant::Grid, &suffix);
    let temporary = output.with_extension("stale.part.webp");
    publish_job(
        &g.state,
        &job,
        "test-lease",
        &stale,
        &suffix,
        &output,
        &temporary,
    )
    .await?;
    let (attempts, error, lease): (i16, Option<String>, Option<String>) = sqlx::query_as(
        "SELECT attempts,error,lease FROM previews WHERE media_id=$1 AND variant='grid'",
    )
    .bind(id)
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!((attempts, error, lease), (0, None, None));
    let cached: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM cached_previews WHERE media_id=$1 AND variant='grid'",
    )
    .bind(id)
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(cached, 0);
    assert!(!temporary.exists());
    assert!(!output.exists());

    // A render failure under a stale profile revision still resets the job
    // instead of consuming attempts or recording the error.
    fs::write(
        g.state.settings.source.join("Ada/Trip/2.jpg"),
        b"not an image",
    )?;
    sqlx::query(
        "UPDATE previews SET attempts=2,error='previous',lease='test-lease' WHERE media_id=$1 AND variant='grid'",
    )
    .bind(id)
    .execute(&g.state.db)
    .await?;
    let failing_job = Job { attempts: 2, ..job };
    let failing_temporary = output.with_extension("stale-failure.part.webp");
    publish_job(
        &g.state,
        &failing_job,
        "test-lease",
        &stale,
        &suffix,
        &output,
        &failing_temporary,
    )
    .await?;
    let (attempts, error, lease, due): (i16, Option<String>, Option<String>, bool) =
        sqlx::query_as(
            "SELECT attempts,error,lease,next_at<=now() FROM previews WHERE media_id=$1 AND variant='grid'",
        )
        .bind(id)
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!((attempts, error, lease), (0, None, None));
    assert!(due);
    assert!(!failing_temporary.exists());
    let cached: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM cached_previews WHERE media_id=$1 AND variant='grid'",
    )
    .bind(id)
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(cached, 0);
    Ok(())
}

#[sqlx::test]
async fn remove_preview_file_reports_non_file_errors(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let id = g.id("2.jpg").await?;
    let path = preview_path(&g.state, id, 1, Variant::Grid, "1.webp");
    fs::create_dir_all(&path)?;
    let error = remove_preview_file(&g.state, id, 1, Variant::Grid, "1.webp")
        .await
        .expect_err("a directory must not be removed as a preview file");
    assert!(error.to_string().contains("directory"), "{error:#}");
    assert!(path.is_dir());
    Ok(())
}

#[sqlx::test]
async fn evict_skips_locked_rows_and_locked_eviction(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let id = g.id("2.jpg").await?;
    record_cache(&g, id, Variant::Large, "1.webp").await?;
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .cache_bytes = 1;

    let mut holder = g.state.db.begin().await?;
    sqlx::query(
        "SELECT 1 FROM cached_previews WHERE media_id=$1 AND version=1 AND variant='large' FOR UPDATE",
    )
    .bind(id)
    .execute(&mut *holder)
    .await?;
    evict(&g.state).await?;
    holder.rollback().await?;
    let remaining: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM cached_previews WHERE media_id=$1 AND variant='large'",
    )
    .bind(id)
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(remaining, 1);

    let mut holder = g.state.db.acquire().await?;
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(EVICT_LOCK)
        .execute(&mut *holder)
        .await?;
    evict(&g.state).await?;
    let remaining: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM cached_previews WHERE media_id=$1 AND variant='large'",
    )
    .bind(id)
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(remaining, 1);
    sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(EVICT_LOCK)
        .execute(&mut *holder)
        .await?;
    evict(&g.state).await?;
    let remaining: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM cached_previews WHERE media_id=$1 AND variant='large'",
    )
    .bind(id)
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(remaining, 0);
    Ok(())
}
