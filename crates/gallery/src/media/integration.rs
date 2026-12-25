use super::{
    EVICT_LOCK, Format, Job, MediaKind, Preview, Variant, backfill, evict, next, preview,
    preview_path, profiles, publish_job, remove_expired_parts, remove_preview_file,
    remove_retired_previews, render_video_frame, render_video_frame_with_fallback, run_tool,
    work_delay,
};
use crate::scan::integration::{Gallery, decode};
use anyhow::Result;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    fs::{self, File, FileTimes},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};
use tokio::process::Command;

async fn gallery_with_empty_queue(db: PgPool) -> Result<Gallery> {
    let gallery = Gallery::new(db).await?;
    sqlx::query("DELETE FROM previews")
        .execute(&gallery.state.db)
        .await?;
    Ok(gallery)
}

#[sqlx::test]
async fn rebuild_retires_old_preview_files_for_the_worker(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let id = g.id("2.jpg").await?;
    let old = preview_path(&g.state, id, 1, Variant::Grid, "1.webp");
    write_cached_file(&old)?;
    record_cache(&g, id, Variant::Grid, "1.webp").await?;
    crate::scan::queue_rebuild(&g.state.db)
        .await?
        .expect("queued rebuild");
    crate::scan::tick(&g.state).await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    let new = preview_path(&g.state, g.id("2.jpg").await?, 1, Variant::Grid, "1.webp");
    assert_ne!(new, old);
    write_cached_file(&new)?;
    remove_retired_previews(&g.state).await?;
    assert!(!old.exists());
    assert!(new.exists());
    let pending: i64 = sqlx::query_scalar("SELECT count(*) FROM retired_previews")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(pending, 0);
    Ok(())
}

async fn published(
    gallery: &Gallery,
    id: i64,
    variant: Variant,
    format: Format,
) -> Result<PathBuf> {
    let Preview::Ready {
        path,
        current: true,
    } = preview(&gallery.state, id, 1, variant).await?
    else {
        anyhow::bail!("Expected a published preview for {variant:?}");
    };
    let bytes = fs::read(&path)?;
    assert_eq!(
        path.extension().and_then(|value| value.to_str()),
        Some(format.extension())
    );
    match format {
        Format::Jpeg => {
            assert!(bytes.starts_with(&[0xff, 0xd8]));
            assert!(bytes.ends_with(&[0xff, 0xd9]));
        }
        Format::Webp => {
            assert!(bytes.starts_with(b"RIFF"));
            assert_eq!(bytes.get(8..12), Some(b"WEBP".as_slice()));
        }
        Format::Avif => assert_eq!(bytes.get(4..12), Some(b"ftypavif".as_slice())),
    }
    let (cached_bytes, queued): (i64, bool) = sqlx::query_as(
        "SELECT bytes, EXISTS(
            SELECT 1 FROM previews WHERE media_id=$1 AND version=1 AND variant=$2
         ) FROM cached_previews WHERE media_id=$1 AND version=1 AND variant=$2",
    )
    .bind(id)
    .bind(variant)
    .fetch_one(&gallery.state.db)
    .await?;
    assert_eq!(cached_bytes, i64::try_from(bytes.len())?);
    assert!(!queued);
    Ok(path)
}

async fn generate_photo(g: &Gallery) -> Result<()> {
    run_tool(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=s=1920x1080",
                "-frames:v",
                "1",
                "-threads",
                "1",
                "-y",
            ])
            .arg(g.state.settings.source.join("Ada/Trip/2.jpg")),
    )
    .await?;
    Ok(())
}

async fn generate_video(g: &Gallery) -> Result<()> {
    run_tool(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=128x96:rate=5",
                "-t",
                "1",
                "-c:v",
                "libx264",
                "-threads",
                "1",
                "-y",
            ])
            .arg(g.state.settings.source.join("Ada/clip.mp4")),
    )
    .await?;
    Ok(())
}

#[sqlx::test]
async fn worker_renders_both_image_sizes(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    generate_photo(&g).await?;
    let id = g.id("2.jpg").await?;
    for (variant, width) in [(Variant::Grid, "480"), (Variant::Large, "1600")] {
        preview(&g.state, id, 1, variant).await?;
        assert!(next(&g.state).await?);
        let path = published(&g, id, variant, Format::Webp).await?;
        let actual = run_tool(
            Command::new("ffprobe")
                .args([
                    "-v",
                    "error",
                    "-show_entries",
                    "stream=width",
                    "-of",
                    "csv=p=0",
                ])
                .arg(path),
        )
        .await?;
        assert_eq!(std::str::from_utf8(&actual)?.trim(), width);
    }
    assert!(!next(&g.state).await?);
    Ok(())
}

#[sqlx::test]
async fn encoding_changes_replace_saved_thumbnails_and_regenerate_large_previews_on_demand(
    db: PgPool,
) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    generate_photo(&g).await?;
    let id = g.id("2.jpg").await?;
    let settings = "/api/preview-settings";
    let initial = g.get(settings).await?;
    assert_eq!(initial["grid"], json!({"format": "webp", "quality": 85}));
    assert_eq!(initial["large"], json!({"format": "webp", "quality": 92}));
    assert_eq!(initial["persistent_bytes"], 0);

    let old = preview_path(&g.state, id, 1, Variant::Grid, "");
    write_cached_file(&old)?;
    record_cache(&g, id, Variant::Grid, "").await?;
    let path = format!("/api/preview/{id}/1/grid");
    let request = |url: &str, etag: Option<axum::http::HeaderValue>| {
        let mut request = axum::http::Request::get(url).header("cookie", &g.cookie);
        if let Some(etag) = etag {
            request = request.header("if-none-match", etag);
        }
        request.body(axum::body::Body::empty())
    };
    assert_eq!(
        g.request(request(&path, None)?).await?.headers()["content-type"],
        "image/jpeg"
    );

    preview(&g.state, id, 1, Variant::Large).await?;
    // The raster request above raised its priority. Render through both jobs.
    assert!(next(&g.state).await?);
    assert!(next(&g.state).await?);
    let old_grid = published(&g, id, Variant::Grid, Format::Webp).await?;
    let old_large = published(&g, id, Variant::Large, Format::Webp).await?;
    let old_etag = g.request(request(&path, None)?).await?.headers()["etag"].clone();
    assert_eq!(
        g.request(request(&path, Some(old_etag.clone()))?)
            .await?
            .status(),
        304
    );

    assert_eq!(
        g.post(
            settings,
            json!({
                "grid": {"format": "avif", "quality": 0},
                "large": {"format": "jpeg", "quality": 88},
            })
        )
        .await?
        .status(),
        400
    );
    let options = json!({
        "grid": {"format": "jpeg", "quality": 85},
        "large": {"format": "avif", "quality": 75},
    });
    assert_eq!(g.post(settings, options.clone()).await?.status(), 200);
    let fallback = g.request(request(&path, Some(old_etag.clone()))?).await?;
    assert_eq!(fallback.status(), 200);
    assert_eq!(fallback.headers()["content-type"], "image/webp");
    assert_eq!(fallback.headers()["cache-control"], "private, no-store");
    assert!(old_grid.exists());
    assert!(next(&g.state).await?);
    let new_grid = published(&g, id, Variant::Grid, Format::Jpeg).await?;
    let response = g.request(request(&path, Some(old_etag))?).await?;
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "image/jpeg");
    assert!(!next(&g.state).await?);

    let large = format!("/api/preview/{id}/1/large");
    assert_eq!(g.request(request(&large, None)?).await?.status(), 202);
    assert!(next(&g.state).await?);
    let new_large = published(&g, id, Variant::Large, Format::Avif).await?;
    assert_eq!(
        g.request(request(&large, None)?).await?.headers()["content-type"],
        "image/avif"
    );
    assert_eq!(
        g.get(settings).await?["persistent_bytes"],
        fs::metadata(&new_grid)?.len()
    );
    assert_eq!(g.post(settings, options).await?.status(), 200);
    assert!(!next(&g.state).await?);
    remove_retired_previews(&g.state).await?;
    assert!(!old.exists() && !old_grid.exists() && !old_large.exists());
    assert!(new_grid.exists() && new_large.exists());
    Ok(())
}

#[sqlx::test]
async fn environment_overrides_lock_preview_options_and_win_over_saves(db: PgPool) -> Result<()> {
    let mut g = gallery_with_empty_queue(db).await?;
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .preview_overrides = profiles::EnvOverrides {
        grid: profiles::FieldOverrides {
            format: Some(Format::Jpeg),
            quality: Some(72),
        },
        large: profiles::FieldOverrides {
            format: None,
            quality: Some(65),
        },
    };
    profiles::apply_env(&g.state).await?;
    let initial = g.get("/api/preview-settings").await?;
    assert_eq!(initial["grid"], json!({"format": "jpeg", "quality": 72}));
    assert_eq!(initial["large"], json!({"format": "webp", "quality": 65}));
    assert_eq!(
        initial["defaults"],
        json!({
            "grid": {"format": "webp", "quality": 85},
            "large": {"format": "webp", "quality": 92},
        })
    );
    assert_eq!(
        initial["overrides"],
        json!({
            "grid": {"format": true, "quality": true},
            "large": {"format": false, "quality": true},
        })
    );

    let response = g
        .post(
            "/api/preview-settings",
            json!({
                "grid": {"format": "avif", "quality": 90},
                "large": {"format": "avif", "quality": 75},
            }),
        )
        .await?;
    assert_eq!(response.status(), 200);
    let saved = decode(response).await?;
    assert_eq!(saved["grid"], json!({"format": "jpeg", "quality": 72}));
    assert_eq!(saved["large"], json!({"format": "avif", "quality": 65}));

    let response = g
        .post(
            "/api/preview-settings",
            json!({
                "grid": initial["defaults"]["grid"],
                "large": initial["defaults"]["large"],
            }),
        )
        .await?;
    assert_eq!(response.status(), 200);
    let reset = decode(response).await?;
    assert_eq!(reset["grid"], json!({"format": "jpeg", "quality": 72}));
    assert_eq!(reset["large"], json!({"format": "webp", "quality": 65}));
    Ok(())
}

#[sqlx::test]
async fn worker_extracts_video_poster_and_metadata(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    let mut settings = profiles::settings(&g.state).await?;
    settings.grid.format = Format::Avif;
    profiles::save(&g.state, &settings).await?;
    run_tool(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=128x96:rate=5",
                "-t",
                "1",
                "-c:v",
                "libx264",
                "-threads",
                "1",
                "-y",
            ])
            .arg(g.state.settings.source.join("Ada/clip.mp4")),
    )
    .await?;
    let id = g.id("clip.mp4").await?;
    preview(&g.state, id, 1, Variant::Grid).await?;
    assert!(next(&g.state).await?);
    published(&g, id, Variant::Grid, Format::Avif).await?;
    let metadata: Value = sqlx::query_scalar("SELECT video_metadata FROM media WHERE id=$1")
        .bind(id)
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(metadata["streams"][0]["codec_name"], "h264");
    assert_eq!(metadata["streams"][0]["width"], 128);
    assert_eq!(metadata["streams"][0]["height"], 96);
    Ok(())
}

#[sqlx::test]
async fn video_hover_previews_are_three_separate_frames(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    let input = g.state.settings.source.join("Ada/clip.mp4");
    run_tool(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=128x96:rate=5",
                "-t",
                "2",
                "-c:v",
                "libx264",
                "-threads",
                "1",
                "-y",
            ])
            .arg(input),
    )
    .await?;
    let id = g.id("clip.mp4").await?;
    let mut frames = Vec::new();
    for variant in [Variant::VideoStart, Variant::VideoMiddle, Variant::VideoEnd] {
        assert!(matches!(
            preview(&g.state, id, 1, variant).await?,
            Preview::Pending
        ));
        assert!(next(&g.state).await?);
        frames.push(fs::read(published(&g, id, variant, Format::Webp).await?)?);
    }
    assert_ne!(frames[0], frames[1]);
    assert_ne!(frames[1], frames[2]);
    assert_ne!(frames[0], frames[2]);
    Ok(())
}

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

fn write_cached_file(path: &Path) -> Result<()> {
    fs::create_dir_all(path.parent().expect("cache bucket"))?;
    fs::write(path, b"jpeg")?;
    Ok(())
}

async fn record_cache(g: &Gallery, id: i64, variant: Variant, suffix: &str) -> Result<()> {
    sqlx::query("INSERT INTO cached_previews(media_id,version,variant,bytes,file_suffix) VALUES($1,1,$2,4,$3)")
        .bind(id)
        .bind(variant)
        .bind(suffix)
        .execute(&g.state.db)
        .await?;
    Ok(())
}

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

#[sqlx::test]
async fn video_render_handles_jpeg_and_webp_profiles(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    generate_video(&g).await?;
    let input = File::open(g.state.settings.source.join("Ada/clip.mp4"))?;
    let scratch = g.state.settings.cache.join("render-test");
    fs::create_dir_all(&scratch)?;
    let jpeg_profile = profiles::Profile {
        format: Format::Jpeg,
        quality: 80,
        revision: 1,
    };
    let jpeg_output = scratch.join("frame.jpg");
    render_video_frame(&input, &jpeg_profile, &jpeg_output, 0.0).await?;
    let jpeg = fs::read(&jpeg_output)?;
    assert!(jpeg.starts_with(&[0xff, 0xd8]));
    assert!(jpeg.ends_with(&[0xff, 0xd9]));

    let webp_profile = profiles::Profile {
        format: Format::Webp,
        quality: 85,
        revision: 1,
    };
    let fallback_output = scratch.join("fallback.webp");
    render_video_frame_with_fallback(&input, &webp_profile, &fallback_output, 999.0).await?;
    let fallback = fs::read(&fallback_output)?;
    assert!(fallback.starts_with(b"RIFF"));
    assert_eq!(fallback.get(8..12), Some(b"WEBP".as_slice()));
    Ok(())
}
