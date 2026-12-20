use crate::{State, scan};
use anyhow::{Context, Result, ensure};
use sqlx::FromRow;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    fs,
    process::Command,
    time::{sleep, timeout},
};
use uuid::Uuid;

#[derive(FromRow)]
pub struct Source {
    pub path: String,
    pub kind: String,
    pub version: i64,
}

#[derive(FromRow)]
struct Job {
    media_id: i64,
    version: i64,
    variant: String,
    attempts: i16,
    path: String,
    kind: String,
}

#[derive(FromRow)]
struct Cached {
    media_id: i64,
    version: i64,
    variant: String,
    bytes: i64,
}

pub async fn source(state: &State, id: i64) -> sqlx::Result<Option<Source>> {
    sqlx::query_as("SELECT path,kind,version FROM media WHERE id=$1 AND available")
        .bind(id)
        .fetch_optional(&state.db)
        .await
}

fn preview_extension(variant: &str) -> &str {
    if variant == "animated" { "webp" } else { "jpg" }
}

pub fn preview_path(state: &State, id: i64, version: i64, variant: &str) -> PathBuf {
    state
        .settings
        .cache
        .join((id / 1000).to_string())
        .join(format!(
            "{id}-{version}-{variant}.{}",
            preview_extension(variant)
        ))
}

pub enum Preview {
    Ready(PathBuf),
    Pending,
    Failed,
}

pub async fn preview(state: &State, id: i64, version: i64, variant: &str) -> Result<Preview> {
    let path = preview_path(state, id, version, variant);
    if let Ok(metadata) = fs::metadata(&path).await {
        sqlx::query(
            "INSERT INTO cached_previews(media_id,version,variant,bytes) VALUES($1,$2,$3,$4)
             ON CONFLICT(media_id,version,variant) DO UPDATE SET touched=now()
             WHERE cached_previews.touched<now()-interval '10 minutes'",
        )
        .bind(id)
        .bind(version)
        .bind(variant)
        .bind(i64::try_from(metadata.len())?)
        .execute(&state.db)
        .await?;
        return Ok(Preview::Ready(path));
    }
    let attempts: i16 = sqlx::query_scalar(
        "WITH raised AS (
           INSERT INTO previews(media_id,version,variant,priority) VALUES($1,$2,$3,10)
           ON CONFLICT(media_id,version,variant)
           DO UPDATE SET priority=excluded.priority WHERE previews.priority<excluded.priority RETURNING attempts
         )
         SELECT COALESCE((SELECT attempts FROM raised),
           (SELECT attempts FROM previews WHERE media_id=$1 AND version=$2 AND variant=$3),0)::smallint",
    )
    .bind(id)
    .bind(version)
    .bind(variant)
    .fetch_one(&state.db)
    .await?;
    Ok(if attempts >= 3 {
        Preview::Failed
    } else {
        Preview::Pending
    })
}

pub async fn run(state: State) -> Result<()> {
    fs::create_dir_all(&state.settings.cache)
        .await
        .with_context(|| {
            format!(
                "Could not create preview cache {}",
                state.settings.cache.display()
            )
        })?;
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..state.settings.workers {
        // Clone the cheap Arc/PgPool-backed State handle so each spawned
        // worker task owns a 'static handle.
        tasks.spawn(work(state.clone()));
    }
    tasks.spawn(maintain(state));
    if let Some(result) = tasks.join_next().await {
        result?;
    }
    anyhow::bail!("Preview worker exited")
}

async fn work(state: State) {
    loop {
        match next(&state).await {
            Ok(true) => {}
            Ok(false) => sleep(Duration::from_secs(2)).await,
            Err(error) => {
                tracing::warn!(%error, "Preview queue processing failed");
                sleep(Duration::from_secs(4)).await;
            }
        }
    }
}

async fn next(state: &State) -> Result<bool> {
    if scan::check_source(state).await.is_err() {
        return Ok(false);
    }
    let lease = Uuid::new_v4().to_string();
    let job: Option<Job> = sqlx::query_as(
        "WITH candidate AS (
           SELECT p.media_id,p.version,p.variant FROM previews p
           JOIN media m ON m.id=p.media_id AND m.version=p.version AND m.available
           WHERE p.attempts<3 AND p.next_at<=now()
           ORDER BY p.priority DESC,p.next_at,p.media_id FOR UPDATE OF p SKIP LOCKED LIMIT 1
         ), leased AS (
           UPDATE previews p SET next_at=now()+interval '4 minutes', lease=$1
           FROM candidate c WHERE (p.media_id,p.version,p.variant)=(c.media_id,c.version,c.variant)
           RETURNING p.media_id,p.version,p.variant,p.attempts
         )
         SELECT l.*,m.path,m.kind FROM leased l JOIN media m ON m.id=l.media_id",
    )
    .bind(&lease)
    .fetch_optional(&state.db)
    .await?;
    let Some(job) = job else { return Ok(false) };
    let output = preview_path(state, job.media_id, job.version, &job.variant);
    let temporary =
        output.with_extension(format!("{lease}.part.{}", preview_extension(&job.variant)));
    let result = async {
        scan::check_media_source(state, &job.path).await?;
        let metadata = render(state, &job, &temporary).await?;
        scan::check_media_source(state, &job.path).await?;
        Ok::<_, anyhow::Error>(metadata)
    }
    .await;
    if let Err(error) = &result {
        let _ = fs::remove_file(&temporary).await;
        let online = scan::check_media_source(state, &job.path).await.is_ok();
        sqlx::query(
            "UPDATE previews SET attempts=attempts+$5,error=$6,lease=NULL,
             next_at=now()+make_interval(secs=>$7) WHERE media_id=$1 AND version=$2 AND variant=$3 AND lease=$4",
        ).bind(job.media_id).bind(job.version).bind(&job.variant).bind(&lease)
            .bind(i16::from(online)).bind(format!("{error:#}").chars().take(500).collect::<String>())
            .bind(f64::from(15 * (job.attempts + 1)))
            .execute(&state.db).await?;
        return Ok(true);
    }

    let mut transaction = state.db.begin().await?;
    let locked: Option<bool> = sqlx::query_scalar(
        "SELECT true FROM previews WHERE media_id=$1 AND version=$2 AND variant=$3 AND lease=$4 FOR UPDATE",
    ).bind(job.media_id).bind(job.version).bind(&job.variant).bind(&lease)
        .fetch_optional(&mut *transaction).await?;
    if locked.is_none() {
        let _ = fs::remove_file(&temporary).await;
        return Ok(true);
    }
    let bytes = i64::try_from(
        fs::metadata(&temporary)
            .await
            .with_context(|| format!("Could not read temporary preview {}", temporary.display()))?
            .len(),
    )?;
    fs::rename(&temporary, &output)
        .await
        .with_context(|| format!("Could not publish preview {}", output.display()))?;
    sqlx::query(
        "INSERT INTO cached_previews(media_id,version,variant,bytes) VALUES($1,$2,$3,$4)
         ON CONFLICT(media_id,version,variant) DO UPDATE SET bytes=excluded.bytes,touched=now()",
    )
    .bind(job.media_id)
    .bind(job.version)
    .bind(&job.variant)
    .bind(bytes)
    .execute(&mut *transaction)
    .await?;
    sqlx::query("DELETE FROM previews WHERE media_id=$1 AND version=$2 AND variant=$3")
        .bind(job.media_id)
        .bind(job.version)
        .bind(&job.variant)
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    if let Ok(Some(metadata)) = result {
        sqlx::query("UPDATE media SET video_metadata=$3 WHERE id=$1 AND version=$2")
            .bind(job.media_id)
            .bind(job.version)
            .bind(metadata)
            .execute(&state.db)
            .await?;
    }
    Ok(true)
}

async fn render(state: &State, job: &Job, output: &Path) -> Result<Option<serde_json::Value>> {
    let input = scan::safe_path(state, &job.path)
        .await
        .with_context(|| format!("Could not access original {}", job.path))?;
    let parent = output.parent().context("Preview directory is missing")?;
    fs::create_dir_all(parent).await.with_context(|| {
        format!(
            "Could not create preview cache directory {}",
            parent.display()
        )
    })?;
    let pixels = if job.variant == "large" {
        "1600"
    } else {
        "480"
    };
    if job.kind == "image" {
        run_tool(
            Command::new("vipsthumbnail")
                .env("VIPS_CONCURRENCY", "1")
                .args(["--size", pixels, "--output"])
                .arg(output)
                .arg(&input),
        )
        .await
        .context("Could not render image preview")?;
        return Ok(None);
    }
    let metadata = video_metadata(&input).await;
    if job.variant == "animated"
        && let Some(duration) = metadata.as_ref().and_then(video_duration)
    {
        render_animation(&input, output, video_sample_times(duration)).await?;
        if fs::metadata(output).await.is_ok_and(|file| file.len() > 0) {
            return Ok(metadata);
        }
    }

    run_tool(
        Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-threads", "1", "-i"])
            .arg(&input)
            .args([
                "-map",
                "0:v:0",
                "-frames:v",
                "1",
                "-vf",
                "scale=480:480:force_original_aspect_ratio=decrease",
                "-threads",
                "1",
                "-y",
            ])
            .arg(output),
    )
    .await
    .context("Could not render video preview")?;
    Ok(metadata)
}

async fn video_metadata(input: &Path) -> Option<serde_json::Value> {
    run_tool(
        Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=codec_name,width,height,duration:format=duration",
                "-of",
                "json",
            ])
            .arg(input),
    )
    .await
    .ok()
    .and_then(|output| serde_json::from_slice(&output).ok())
}

fn video_duration(metadata: &serde_json::Value) -> Option<f64> {
    [
        &metadata["streams"][0]["duration"],
        &metadata["format"]["duration"],
    ]
    .into_iter()
    .filter_map(|value| value.as_str()?.parse::<f64>().ok())
    .find(|duration| duration.is_finite() && *duration > 0.0)
}

fn video_sample_times(duration: f64) -> [f64; 3] {
    if duration > 60.0 {
        [30.0, duration / 2.0, duration - 30.0]
    } else {
        [duration / 4.0, duration / 2.0, duration * 0.75]
    }
}

async fn render_animation(input: &Path, output: &Path, sample_times: [f64; 3]) -> Result<()> {
    let mut command = Command::new("ffmpeg");
    command.args(["-nostdin", "-v", "error", "-filter_complex_threads", "1"]);
    for seconds in sample_times {
        command
            .arg("-ss")
            .arg(format!("{seconds:.6}"))
            .args(["-threads", "1", "-i"])
            .arg(input);
    }
    // Read one frame after each seek, then assign two seconds to each still.
    let filters = concat!(
        "[0:v:0]trim=end_frame=1,setpts=PTS-STARTPTS[first];",
        "[1:v:0]trim=end_frame=1,setpts=PTS-STARTPTS[middle];",
        "[2:v:0]trim=end_frame=1,setpts=PTS-STARTPTS[last];",
        "[first][middle][last]concat=n=3:v=1:a=0,settb=1/1000,setpts=N*2000,",
        "scale=480:480:force_original_aspect_ratio=decrease[out]"
    );
    run_tool(
        command
            .args([
                "-filter_complex",
                filters,
                "-map",
                "[out]",
                "-fps_mode",
                "passthrough",
            ])
            .args([
                "-c:v",
                "libwebp_anim",
                "-q:v",
                "74",
                "-loop",
                "0",
                "-threads",
                "1",
                "-y",
            ])
            .arg(output),
    )
    .await
    .context("Could not render animated video preview")?;
    Ok(())
}

async fn run_tool(command: &mut Command) -> Result<Vec<u8>> {
    let result = timeout(Duration::from_secs(90), command.kill_on_drop(true).output())
        .await
        .context("Media processing timed out")??;
    ensure!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr).trim()
    );
    Ok(result.stdout)
}

async fn maintain(state: State) {
    let mut last_clean = None;
    loop {
        if last_clean
            .is_none_or(|time: tokio::time::Instant| time.elapsed() >= Duration::from_secs(3600))
        {
            if let Err(error) = remove_expired_parts(&state).await {
                tracing::warn!(%error, "Could not clean temporary preview files");
            }
            last_clean = Some(tokio::time::Instant::now());
        }
        if let Err(error) = evict(&state).await {
            tracing::warn!(%error, "Could not evict cached previews");
        }
        sleep(Duration::from_secs(60)).await;
    }
}

async fn remove_expired_parts(state: &State) -> Result<()> {
    let mut buckets = fs::read_dir(&state.settings.cache).await?;
    while let Some(bucket) = buckets.next_entry().await? {
        if !bucket.file_type().await?.is_dir() {
            continue;
        }
        let mut files = fs::read_dir(bucket.path()).await?;
        while let Some(file) = files.next_entry().await? {
            let name = file.file_name();
            let name = name.to_string_lossy();
            if (name.ends_with(".part.jpg") || name.ends_with(".part.webp"))
                && file
                    .metadata()
                    .await
                    .and_then(|m| m.modified())
                    .is_ok_and(|modified| {
                        modified
                            .elapsed()
                            .is_ok_and(|age| age > Duration::from_secs(900))
                    })
            {
                let _ = fs::remove_file(file.path()).await;
            }
        }
    }
    Ok(())
}

async fn evict(state: &State) -> Result<()> {
    let mut transaction = state.db.begin().await?;
    let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock(709470042)")
        .fetch_one(&mut *transaction)
        .await?;
    if !locked {
        return Ok(());
    }
    let mut total: i64 =
        sqlx::query_scalar("SELECT COALESCE(sum(bytes),0)::bigint FROM cached_previews")
            .fetch_one(&mut *transaction)
            .await?;
    let limit = i64::try_from(state.settings.cache_bytes).unwrap_or(i64::MAX);
    while total > limit {
        let batch: Vec<Cached> = sqlx::query_as(
            "SELECT media_id,version,variant,bytes FROM cached_previews ORDER BY touched LIMIT 128 FOR UPDATE SKIP LOCKED",
        ).fetch_all(&mut *transaction).await?;
        if batch.is_empty() {
            break;
        }
        for item in batch {
            let path = preview_path(state, item.media_id, item.version, &item.variant);
            match fs::remove_file(path).await {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
            sqlx::query(
                "DELETE FROM cached_previews WHERE media_id=$1 AND version=$2 AND variant=$3",
            )
            .bind(item.media_id)
            .bind(item.version)
            .bind(item.variant)
            .execute(&mut *transaction)
            .await?;
            total -= item.bytes;
            if total <= limit {
                break;
            }
        }
    }
    transaction.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{video_duration, video_sample_times};

    #[test]
    fn samples_long_videos_thirty_seconds_from_each_end_and_at_the_midpoint() {
        assert_eq!(video_sample_times(150.0), [30.0, 75.0, 120.0]);
    }

    #[test]
    fn spreads_out_samples_when_thirty_second_offsets_would_overlap() {
        assert_eq!(video_sample_times(12.0), [3.0, 6.0, 9.0]);
        assert_eq!(video_sample_times(60.0), [15.0, 30.0, 45.0]);
    }

    #[test]
    fn uses_video_stream_duration_before_falling_back_to_container_duration() {
        let mut metadata = serde_json::json!({
            "streams": [{"duration": "90.5"}], "format": {"duration": "120.0"}
        });
        assert_eq!(video_duration(&metadata), Some(90.5));
        metadata["streams"][0]["duration"] = "N/A".into();
        assert_eq!(video_duration(&metadata), Some(120.0));
        assert_eq!(
            video_duration(&serde_json::json!({"format": {"duration": "NaN"}})),
            None
        );
    }
}

#[cfg(all(test, feature = "postgres-tests"))]
mod integration;
