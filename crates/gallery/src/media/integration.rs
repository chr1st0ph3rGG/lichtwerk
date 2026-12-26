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

mod background;
mod cache;
mod failures;
mod rendering;

async fn gallery_with_empty_queue(db: PgPool) -> Result<Gallery> {
    let gallery = Gallery::new(db).await?;
    sqlx::query("DELETE FROM previews")
        .execute(&gallery.state.db)
        .await?;
    Ok(gallery)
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
