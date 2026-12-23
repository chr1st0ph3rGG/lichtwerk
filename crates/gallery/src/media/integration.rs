use super::{
    Format, Preview, Variant, evict, next, preview, preview_path, profiles, remove_expired_parts,
    remove_retired_previews, run_tool,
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
    assert_eq!(initial["grid"], json!({"format": "webp", "quality": 80}));
    assert_eq!(initial["large"], json!({"format": "webp", "quality": 88}));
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
            "grid": {"format": "webp", "quality": 80},
            "large": {"format": "webp", "quality": 88},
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
