use super::{
    Preview, Variant, evict, next, preview, preview_path, remove_expired_parts,
    remove_retired_previews, run_tool,
};
use crate::scan::integration::Gallery;
use anyhow::Result;
use serde_json::Value;
use sqlx::PgPool;
use std::{
    fs::{self, File, FileTimes},
    path::Path,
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
    let old = preview_path(&g.state, id, 1, Variant::Grid);
    write_cached_file(&old)?;
    preview(&g.state, id, 1, Variant::Grid).await?;
    crate::scan::queue_rebuild(&g.state.db)
        .await?
        .expect("queued rebuild");
    crate::scan::tick(&g.state).await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    let new = preview_path(&g.state, g.id("2.jpg").await?, 1, Variant::Grid);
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

async fn published_jpeg(gallery: &Gallery, id: i64, variant: Variant) -> Result<()> {
    let path = preview_path(&gallery.state, id, 1, variant);
    let bytes = fs::read(&path)?;
    assert!(bytes.starts_with(&[0xff, 0xd8]));
    assert!(bytes.ends_with(&[0xff, 0xd9]));
    assert!(matches!(
        preview(&gallery.state, id, 1, variant).await?,
        Preview::Ready(found) if found == path
    ));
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
    Ok(())
}

#[sqlx::test]
async fn worker_renders_both_image_sizes(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    let image = g.state.settings.source.join("Ada/Trip/2.jpg");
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
            .arg(image),
    )
    .await?;
    let id = g.id("2.jpg").await?;
    for (variant, width) in [(Variant::Grid, "480"), (Variant::Large, "1600")] {
        preview(&g.state, id, 1, variant).await?;
        assert!(next(&g.state).await?);
        published_jpeg(&g, id, variant).await?;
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
                .arg(preview_path(&g.state, id, 1, variant)),
        )
        .await?;
        assert_eq!(std::str::from_utf8(&actual)?.trim(), width);
    }
    assert!(!next(&g.state).await?);
    Ok(())
}

#[sqlx::test]
async fn worker_extracts_video_poster_and_metadata(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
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
    published_jpeg(&g, id, Variant::Grid).await?;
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
async fn video_hover_previews_are_three_separate_jpegs(db: PgPool) -> Result<()> {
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
        published_jpeg(&g, id, variant).await?;
        frames.push(fs::read(preview_path(&g.state, id, 1, variant))?);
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
    let output = preview_path(&g.state, id, 1, Variant::Grid);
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
    let path = preview_path(&g.state, id, 1, Variant::Grid);
    assert_eq!(
        fs::read_dir(path.parent().expect("cache bucket"))?.count(),
        0
    );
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

#[sqlx::test]
async fn eviction_removes_oldest_entries_until_within_limit(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .cache_bytes = 4;
    let id = g.id("2.jpg").await?;
    let old = preview_path(&g.state, id, 1, Variant::Grid);
    let recent = preview_path(&g.state, id, 1, Variant::Large);
    let legacy = preview_path(&g.state, id, 2, Variant::Animated);
    assert_eq!(
        legacy.extension().and_then(|value| value.to_str()),
        Some("webp")
    );
    write_cached_file(&legacy)?;
    for (path, variant) in [(&old, Variant::Grid), (&recent, Variant::Large)] {
        write_cached_file(path)?;
        preview(&g.state, id, 1, variant).await?;
    }
    // A stale row whose file is already gone must still count toward eviction.
    sqlx::query(
        "INSERT INTO cached_previews(media_id,version,variant,bytes,touched)
         VALUES($1,2,'grid',4,now()-interval '2 hours'),
               ($1,2,'animated',4,now()-interval '3 hours')",
    )
    .bind(id)
    .execute(&g.state.db)
    .await?;
    sqlx::query("UPDATE cached_previews SET touched=now()-interval '1 hour' WHERE media_id=$1 AND version=1 AND variant='grid'")
        .bind(id).execute(&g.state.db).await?;
    evict(&g.state).await?;
    assert!(!old.exists());
    assert!(!legacy.exists());
    assert_eq!(fs::read(recent)?, b"jpeg");
    let rows: Vec<(i64, Variant)> = sqlx::query_as("SELECT version,variant FROM cached_previews")
        .fetch_all(&g.state.db)
        .await?;
    assert_eq!(rows, vec![(1, Variant::Large)]);
    Ok(())
}

#[sqlx::test]
async fn cleanup_preserves_fresh_parts_and_published_previews(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    let path = preview_path(&g.state, g.id("2.jpg").await?, 1, Variant::Grid);
    let expired = path.with_extension("expired.part.jpg");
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
