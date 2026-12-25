pub mod profiles;
mod types;

pub use types::{MediaKind, Variant};

use profiles::{Format, Profile};

use crate::{State, scan};
use anyhow::{Context, Result, ensure};
use sqlx::{FromRow, PgConnection, Postgres, Transaction};
use std::{
    fs::File,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    fs,
    process::Command,
    time::{sleep, timeout},
};
use uuid::Uuid;

const BACKFILL_BATCH: i64 = 256;
const EVICT_LOCK: i64 = 709_470_042;
const LARGE_WARM_BATCH: i64 = 256;
const WARM_PRIORITY: i16 = 5;

#[derive(FromRow)]
pub struct Source {
    pub path: String,
    pub kind: MediaKind,
    pub version: i64,
    pub video_metadata: Option<serde_json::Value>,
}

#[derive(FromRow)]
struct Job {
    media_id: i64,
    version: i64,
    variant: Variant,
    attempts: i16,
    path: String,
    kind: MediaKind,
}

#[derive(FromRow)]
struct Cached {
    media_id: i64,
    version: i64,
    variant: Variant,
    bytes: i64,
    file_suffix: String,
}

struct RetiredPreview {
    media_id: i64,
    version: i64,
    variant: Variant,
    file_suffix: String,
}

pub async fn source(state: &State, id: i64) -> sqlx::Result<Option<Source>> {
    sqlx::query_as!(
        Source,
        "SELECT path,kind AS \"kind: _\",version,video_metadata AS \"video_metadata: _\" FROM media WHERE id=$1 AND available",
        id
    )
    .fetch_optional(&state.db)
    .await
}

pub fn preview_path(
    state: &State,
    id: i64,
    version: i64,
    variant: Variant,
    suffix: &str,
) -> PathBuf {
    let suffix = if suffix.is_empty() {
        variant.legacy_extension()
    } else {
        suffix
    };
    state
        .settings
        .cache
        .join((id / 1000).to_string())
        .join(format!("{id}-{version}-{}.{suffix}", variant.as_str()))
}

async fn cached_path(state: &State, path: &Path) -> Option<PathBuf> {
    let cache = fs::canonicalize(&state.settings.cache).await.ok()?;
    let path = fs::canonicalize(path).await.ok()?;
    if path.starts_with(&cache) {
        Some(path)
    } else {
        None
    }
}

pub enum Preview {
    Ready { path: PathBuf, current: bool },
    Pending,
    Failed,
}

pub async fn preview(state: &State, id: i64, version: i64, variant: Variant) -> Result<Preview> {
    let cached = sqlx::query!(
        "SELECT p.revision,p.format AS \"format: Format\",c.file_suffix AS \"file_suffix?\"
         FROM preview_profiles p LEFT JOIN cached_previews c
           ON c.media_id=$1 AND c.version=$2 AND c.variant=$3
         WHERE p.name=$4",
        id,
        version,
        variant as _,
        variant.profile()
    )
    .fetch_one(&state.db)
    .await?;
    // A row with an empty suffix is a tracked legacy JPEG. Once the profile
    // advances, a file with no cache row must not come back after a clear.
    let suffix = cached
        .file_suffix
        .as_deref()
        .or((cached.revision == 1).then_some(""));
    let current_suffix = profiles::file_suffix(cached.revision, cached.format);
    let current = suffix == Some(current_suffix.as_str());
    let path = match suffix {
        Some(suffix) if current || variant.persistent() => {
            cached_path(state, &preview_path(state, id, version, variant, suffix)).await
        }
        _ => None,
    };
    let ready = path.is_some();
    if ready && !variant.persistent() {
        sqlx::query!(
            "UPDATE cached_previews SET touched=now() WHERE media_id=$1 AND version=$2 AND variant=$3
             AND touched<now()-interval '10 minutes'",
            id,
            version,
            variant as _
        )
        .execute(&state.db)
        .await?;
    }
    if current && let Some(path) = path {
        return Ok(Preview::Ready { path, current });
    }
    let attempts: i16 = sqlx::query_scalar!(
        "WITH raised AS (
           INSERT INTO previews(media_id,version,variant,priority) VALUES($1,$2,$3,10)
           ON CONFLICT(media_id,version,variant)
           DO UPDATE SET priority=excluded.priority WHERE previews.priority<excluded.priority RETURNING attempts
         )
         SELECT COALESCE((SELECT attempts FROM raised),
           (SELECT attempts FROM previews WHERE media_id=$1 AND version=$2 AND variant=$3),0)::smallint AS \"attempts!\"",
        id,
        version,
        variant as _
    )
    .fetch_one(&state.db)
    .await?;
    Ok(match path {
        Some(path) => Preview::Ready { path, current },
        None if attempts >= 3 => Preview::Failed,
        None => Preview::Pending,
    })
}

// Keep the media upsert and preview jobs in one statement so that a new
// media version and its preview job are committed together.
pub(crate) async fn reconcile_scan_batch(
    connection: &mut PgConnection,
    scan: i64,
    persons: &[i64],
    albums: &[i64],
    sites: &[i64],
    files: &[scan::FileEntry],
) -> sqlx::Result<()> {
    debug_assert_eq!(persons.len(), files.len());
    debug_assert_eq!(albums.len(), files.len());
    debug_assert_eq!(sites.len(), files.len());
    let paths: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
    let names: Vec<String> = files.iter().map(|file| file.name.clone()).collect();
    let kinds: Vec<String> = files
        .iter()
        .map(|file| file.kind.as_str().to_owned())
        .collect();
    let sizes: Vec<_> = files.iter().map(|file| file.bytes).collect();
    let keys: Vec<_> = files
        .iter()
        .map(|file| crate::filename::sort_key(&file.name))
        .collect();
    let times: Vec<_> = files.iter().map(|file| file.modified).collect();
    // Tag IDs start at 1; 0 encodes no built-in fallback assignment.
    sqlx::query(
        "WITH imported AS (
           INSERT INTO media(path,name,kind,size,modified_ns,filename_order,person_id,album_id,site_id,site_imported,site_lua_managed,last_scan)
           SELECT path,name,kind,size,mtime,filename_order,NULLIF(person,0),NULLIF(album,0),NULLIF(site,0),site<>0,site<>0,$10
           FROM unnest($1::text[],$2::text[],$3::text[],$4::bigint[],$5::bigint[],$6::bytea[],$7::bigint[],$8::bigint[],$9::bigint[])
             AS source(path,name,kind,size,mtime,filename_order,person,album,site)
           ON CONFLICT(path) DO UPDATE SET
             version=media.version+CASE WHEN (media.size,media.modified_ns)<>(excluded.size,excluded.modified_ns) THEN 1 ELSE 0 END,
             video_metadata=CASE WHEN (media.size,media.modified_ns)<>(excluded.size,excluded.modified_ns)
                                 THEN NULL ELSE media.video_metadata END,
             size=excluded.size, modified_ns=excluded.modified_ns, last_scan=excluded.last_scan
           RETURNING id,version,kind,person_id,album_id,site_key
         ), memberships AS (
           INSERT INTO media_tags(media_id,tag_id,tag_namespace,album_site_key,imported)
           SELECT i.id,t.tag,t.namespace,t.site_key,true FROM imported i
           CROSS JOIN LATERAL (VALUES (i.person_id,'person',NULL::bigint),
                                     (i.album_id,'album',i.site_key)) t(tag,namespace,site_key)
           WHERE t.tag IS NOT NULL AND NOT EXISTS (SELECT 1 FROM media m WHERE m.id=i.id)
           ON CONFLICT DO NOTHING
         ), obsolete AS (
           DELETE FROM previews p USING imported i WHERE p.media_id=i.id AND p.version<>i.version
         )
         INSERT INTO previews (media_id,version,variant)
         SELECT id,version,CASE WHEN kind='video' THEN 'video-start' ELSE 'grid' END FROM imported i
         WHERE NOT EXISTS (SELECT 1 FROM media m WHERE m.id=i.id AND m.version=i.version)
         ON CONFLICT DO NOTHING",
    )
    .bind(&paths)
    .bind(&names)
    .bind(&kinds)
    .bind(&sizes)
    .bind(&times)
    .bind(&keys)
    .bind(persons)
    .bind(albums)
    .bind(sites)
    .bind(scan)
    .execute(&mut *connection)
    .await?;
    // Restoring files that were marked missing only updates those rows, so a
    // routine rescan of available media does not rewrite the availability
    // column on every file.
    sqlx::query("UPDATE media SET available=true WHERE path=ANY($1) AND NOT available")
        .bind(&paths)
        .execute(&mut *connection)
        .await?;
    Ok(())
}

pub async fn failures(state: &State) -> sqlx::Result<Vec<(String, Variant, Option<String>)>> {
    let rows = sqlx::query!(
        "SELECT m.name,p.variant AS \"variant: Variant\",p.error FROM previews p JOIN media m ON m.id=p.media_id AND m.available
         WHERE p.attempts>=3 ORDER BY p.next_at DESC LIMIT 50"
    )
    .fetch_all(&state.db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| (row.name, row.variant, row.error))
        .collect())
}

pub async fn retry_previews(state: &State) -> sqlx::Result<u64> {
    Ok(
        sqlx::query!("UPDATE previews SET attempts=0,next_at=now(),error=NULL WHERE attempts>=3")
            .execute(&state.db)
            .await?
            .rows_affected(),
    )
}

// Queue missing grid thumbnails for available media in bounded keyset batches.
// The worker drains jobs between batches so visible requests keep priority.
async fn backfill(state: &State) -> Result<bool> {
    let profile = profiles::profile(&state.db, Variant::Grid.profile()).await?;
    let suffix = profile.file_suffix();
    let mut transaction = state.db.begin().await?;
    let progress: Option<(i64, bool)> = sqlx::query_as(
        "SELECT cursor,complete FROM preview_backfill WHERE singleton FOR UPDATE SKIP LOCKED",
    )
    .fetch_optional(&mut *transaction)
    .await?;
    let Some((cursor, complete)) = progress else {
        return Ok(false);
    };
    if complete {
        return Ok(false);
    }
    let batch: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM media WHERE id>$1 AND available ORDER BY id LIMIT $2")
            .bind(cursor)
            .bind(BACKFILL_BATCH)
            .fetch_all(&mut *transaction)
            .await?;
    if !batch.is_empty() {
        sqlx::query(
            "INSERT INTO previews(media_id,version,variant)
             SELECT m.id,m.version,CASE WHEN m.kind='video' THEN 'video-start' ELSE 'grid' END
             FROM media m
             WHERE m.id=ANY($1) AND m.available
               AND NOT EXISTS (
                 SELECT 1 FROM cached_previews c
                 WHERE c.media_id=m.id AND c.version=m.version
                   AND c.variant=CASE WHEN m.kind='video' THEN 'video-start' ELSE 'grid' END
                   AND c.file_suffix=$2
               )
             ON CONFLICT DO NOTHING",
        )
        .bind(&batch)
        .bind(&suffix)
        .execute(&mut *transaction)
        .await?;
    }
    let scanned = i64::try_from(batch.len())?;
    let finished = scanned < BACKFILL_BATCH;
    let next = if finished {
        0
    } else {
        batch.last().copied().unwrap_or(cursor)
    };
    sqlx::query("UPDATE preview_backfill SET cursor=$1,complete=$2 WHERE singleton")
        .bind(next)
        .bind(finished)
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(!batch.is_empty())
}

/// Queue large previews for the photos of an album while it is being viewed.
/// Returns `None` when the id is not an album tag.
pub async fn warm_album(state: &State, album: i64) -> sqlx::Result<Option<u64>> {
    let namespace: Option<String> = sqlx::query_scalar("SELECT namespace FROM tags WHERE id=$1")
        .bind(album)
        .fetch_optional(&state.db)
        .await?;
    if namespace.as_deref() != Some("album") {
        return Ok(None);
    }
    let suffix = profiles::profile(&state.db, Variant::Large.profile())
        .await?
        .file_suffix();
    let mut cursor = 0i64;
    let mut queued = 0i64;
    loop {
        let (last, scanned, added): (Option<i64>, i64, i64) = sqlx::query_as(
            "WITH batch AS (
               SELECT m.id,m.version
               FROM media_tags r
               JOIN media m ON m.id=r.media_id AND m.available AND m.kind='image'
               WHERE r.tag_id=$1 AND m.id>$2
               ORDER BY m.id
               LIMIT $3
             ), queued AS (
               INSERT INTO previews(media_id,version,variant,priority)
               SELECT b.id,b.version,'large',$4 FROM batch b
               WHERE NOT EXISTS (
                 SELECT 1 FROM cached_previews c
                 WHERE c.media_id=b.id AND c.version=b.version
                   AND c.variant='large' AND c.file_suffix=$5
               )
               ON CONFLICT(media_id,version,variant) DO UPDATE
                 SET priority=excluded.priority
                 WHERE previews.attempts<3 AND previews.priority<excluded.priority
               RETURNING media_id
             )
             SELECT (SELECT max(id) FROM batch),
                    (SELECT count(*) FROM batch),
                    (SELECT count(*) FROM queued)",
        )
        .bind(album)
        .bind(cursor)
        .bind(LARGE_WARM_BATCH)
        .bind(WARM_PRIORITY)
        .bind(&suffix)
        .fetch_one(&state.db)
        .await?;
        queued += added;
        match last {
            Some(last) if scanned >= LARGE_WARM_BATCH => cursor = last,
            _ => break,
        }
    }
    Ok(Some(u64::try_from(queued).unwrap_or(0)))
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
        tasks.spawn(work(state.clone()));
    }
    tasks.spawn(maintain(state));
    supervise(tasks).await
}

async fn supervise(mut tasks: tokio::task::JoinSet<()>) -> Result<()> {
    if let Some(result) = tasks.join_next().await {
        result?;
    }
    anyhow::bail!("Preview worker exited")
}

async fn work(state: State) {
    loop {
        sleep(work_delay(&state).await).await;
    }
}

async fn work_delay(state: &State) -> Duration {
    match next(state).await {
        Ok(true) => Duration::ZERO,
        Ok(false) => match backfill(state).await {
            Ok(true) => Duration::ZERO,
            Ok(false) => Duration::from_secs(2),
            Err(error) => {
                tracing::warn!(%error, "Grid thumbnail backfill failed");
                Duration::from_secs(4)
            }
        },
        Err(error) => {
            tracing::warn!(%error, "Preview queue processing failed");
            Duration::from_secs(4)
        }
    }
}

async fn next(state: &State) -> Result<bool> {
    if scan::check_source(state).await.is_err() {
        return Ok(false);
    }
    let lease = Uuid::new_v4().to_string();
    let job: Option<Job> = sqlx::query_as!(
        Job,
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
         SELECT l.media_id,l.version,l.variant AS \"variant: _\",l.attempts,m.path,m.kind AS \"kind: _\"
         FROM leased l JOIN media m ON m.id=l.media_id",
        &lease
    )
    .fetch_optional(&state.db)
    .await?;
    let Some(job) = job else { return Ok(false) };
    let profile = match profiles::profile(&state.db, job.variant.profile()).await {
        Ok(profile) => profile,
        Err(error) => return fail_job(state, &job, &lease, error.into()).await,
    };
    let suffix = profile.file_suffix();
    let output = preview_path(state, job.media_id, job.version, job.variant, &suffix);
    let temporary = output.with_extension(format!("{lease}.part.{}", profile.format.extension()));
    match publish_job(state, &job, &lease, &profile, &suffix, &output, &temporary).await {
        Ok(()) => Ok(true),
        Err(error) => {
            discard_temporary(&temporary).await;
            fail_job(state, &job, &lease, error).await
        }
    }
}

/// Failure state recorded on a preview job row.
///
/// A failure from a live source consumes one attempt; an unreachable source
/// keeps the attempt count but still backs off. A stale profile revision
/// resets the job instead of recording a failure.
struct Failure {
    attempts: i16,
    error: Option<String>,
    delay: f64,
}

impl Failure {
    fn recorded(job: &Job, online: bool, error: &anyhow::Error) -> Self {
        Self {
            attempts: job.attempts + i16::from(online),
            error: Some(format!("{error:#}").chars().take(500).collect()),
            delay: f64::from(15 * (job.attempts + 1)),
        }
    }

    fn reset() -> Self {
        Self {
            attempts: 0,
            error: None,
            delay: 0.0,
        }
    }
}

async fn discard_temporary(path: &Path) {
    let _ = fs::remove_file(path).await;
}

async fn fail_job(state: &State, job: &Job, lease: &str, error: anyhow::Error) -> Result<bool> {
    let failure = observed_failure(state, job, &error).await;
    let mut transaction = state.db.begin().await?;
    if lock_lease(&mut transaction, job, lease).await? {
        record_failure(&mut transaction, job, &failure).await?;
        transaction.commit().await?;
    }
    Ok(true)
}

/// Captures a failure, consuming an attempt only while the source is reachable.
async fn observed_failure(state: &State, job: &Job, error: &anyhow::Error) -> Failure {
    let online = scan::check_media_source_live(state, &job.path)
        .await
        .is_ok();
    Failure::recorded(job, online, error)
}

/// Locks the job row only when `lease` is still the worker's lease.
async fn lock_lease(connection: &mut PgConnection, job: &Job, lease: &str) -> sqlx::Result<bool> {
    let locked: Option<bool> = sqlx::query_scalar!(
        "SELECT true AS \"locked!\" FROM previews WHERE media_id=$1 AND version=$2 AND variant=$3 AND lease=$4 FOR UPDATE",
        job.media_id,
        job.version,
        job.variant as _,
        lease
    )
    .fetch_optional(connection)
    .await?;
    Ok(locked.is_some())
}

async fn record_failure(
    connection: &mut PgConnection,
    job: &Job,
    failure: &Failure,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE previews SET attempts=$4,error=$5,lease=NULL,next_at=now()+make_interval(secs=>$6)
             WHERE media_id=$1 AND version=$2 AND variant=$3",
        job.media_id,
        job.version,
        job.variant as _,
        failure.attempts,
        failure.error.as_deref(),
        failure.delay
    )
    .execute(connection)
    .await?;
    Ok(())
}

/// Keeps a recorded failure only while the profile revision is still current.
fn failure_at_revision(failure: Option<Failure>, at_revision: bool) -> Failure {
    match failure {
        Some(failure) if at_revision => failure,
        _ => Failure::reset(),
    }
}

async fn publish_job(
    state: &State,
    job: &Job,
    lease: &str,
    profile: &Profile,
    suffix: &str,
    output: &Path,
    temporary: &Path,
) -> Result<()> {
    let (rendered, failure) = render_preview(state, job, profile, temporary).await;
    if let Ok(Some(metadata)) = &rendered {
        update_video_metadata(state, job, metadata).await?;
    }

    let Some((mut transaction, revision)) = lock_job(state, job, lease).await? else {
        discard_temporary(temporary).await;
        return Ok(());
    };
    if revision != profile.revision || rendered.is_err() {
        let failure = failure_at_revision(failure, revision == profile.revision);
        record_failure(&mut transaction, job, &failure).await?;
        transaction.commit().await?;
        discard_temporary(temporary).await;
        return Ok(());
    }
    store_and_publish(transaction, job, suffix, temporary, output).await
}

/// Renders a preview, discarding a failed temporary file and capturing the
/// failure to record once the profile revision is verified.
async fn render_preview(
    state: &State,
    job: &Job,
    profile: &Profile,
    temporary: &Path,
) -> (Result<Option<serde_json::Value>>, Option<Failure>) {
    let rendered = render_job(state, job, profile, temporary).await;
    let failure = match &rendered {
        Ok(_) => None,
        Err(error) => {
            discard_temporary(temporary).await;
            Some(observed_failure(state, job, error).await)
        }
    };
    (rendered, failure)
}

/// Reads the current profile revision and locks the job under this worker's
/// lease, keeping the profile lock ordered before the job lock.
async fn lock_job<'a>(
    state: &'a State,
    job: &Job,
    lease: &str,
) -> sqlx::Result<Option<(Transaction<'a, Postgres>, i64)>> {
    let mut transaction = state.db.begin().await?;
    let revision = sqlx::query_scalar!(
        "SELECT revision FROM preview_profiles WHERE name=$1 FOR SHARE",
        job.variant.profile()
    )
    .fetch_one(&mut *transaction)
    .await?;
    if !lock_lease(&mut transaction, job, lease).await? {
        return Ok(None);
    }
    Ok(Some((transaction, revision)))
}

/// Stores the cache row and publishes the rendered preview file.
async fn store_and_publish(
    mut transaction: Transaction<'_, Postgres>,
    job: &Job,
    suffix: &str,
    temporary: &Path,
    output: &Path,
) -> Result<()> {
    let bytes = i64::try_from(
        fs::metadata(temporary)
            .await
            .with_context(|| format!("Could not read temporary preview {}", temporary.display()))?
            .len(),
    )?;
    store_cached_preview(&mut transaction, job, suffix, bytes).await?;
    publish_preview(transaction, temporary, output).await
}

async fn render_job(
    state: &State,
    job: &Job,
    profile: &Profile,
    temporary: &Path,
) -> Result<Option<serde_json::Value>> {
    scan::check_media_source_live(state, &job.path).await?;
    let metadata = render(state, job, profile, temporary).await?;
    scan::check_media_source_live(state, &job.path).await?;
    Ok(metadata)
}

async fn update_video_metadata(
    state: &State,
    job: &Job,
    metadata: &serde_json::Value,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE media SET video_metadata=$3 WHERE id=$1 AND version=$2",
        job.media_id,
        job.version,
        metadata
    )
    .execute(&state.db)
    .await?;
    Ok(())
}

async fn store_cached_preview(
    transaction: &mut PgConnection,
    job: &Job,
    suffix: &str,
    bytes: i64,
) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO retired_previews(media_id,version,variant,file_suffix)
         SELECT media_id,version,variant,file_suffix FROM cached_previews
         WHERE media_id=$1 AND variant=$3 AND
           ((version=$2 AND file_suffix<>$4) OR ($5 AND version<$2))
         ON CONFLICT DO NOTHING",
        job.media_id,
        job.version,
        job.variant as _,
        suffix,
        job.variant.persistent()
    )
    .execute(&mut *transaction)
    .await?;
    if job.variant.persistent() {
        sqlx::query!(
            "DELETE FROM cached_previews WHERE media_id=$1 AND version<$2 AND variant=$3",
            job.media_id,
            job.version,
            job.variant as _
        )
        .execute(&mut *transaction)
        .await?;
    }
    sqlx::query!(
        "INSERT INTO cached_previews(media_id,version,variant,bytes,file_suffix)
         VALUES($1,$2,$3,$4,$5)
         ON CONFLICT(media_id,version,variant) DO UPDATE
         SET bytes=excluded.bytes,file_suffix=excluded.file_suffix,touched=now()",
        job.media_id,
        job.version,
        job.variant as _,
        bytes,
        suffix
    )
    .execute(&mut *transaction)
    .await?;
    sqlx::query!(
        "DELETE FROM previews WHERE media_id=$1 AND version=$2 AND variant=$3",
        job.media_id,
        job.version,
        job.variant as _
    )
    .execute(&mut *transaction)
    .await?;
    Ok(())
}

async fn publish_preview(
    transaction: Transaction<'_, Postgres>,
    temporary: &Path,
    output: &Path,
) -> Result<()> {
    fs::rename(temporary, output)
        .await
        .with_context(|| format!("Could not publish preview {}", output.display()))?;
    if let Err(error) = transaction.commit().await {
        // A rolled-back transaction must not leave a file the catalog cannot find.
        discard_temporary(output).await;
        return Err(error).context(format!("Could not publish preview {}", output.display()));
    }
    Ok(())
}

async fn render(
    state: &State,
    job: &Job,
    profile: &Profile,
    output: &Path,
) -> Result<Option<serde_json::Value>> {
    let input = scan::open_original(state, &job.path)
        .await
        .with_context(|| format!("Could not access original {}", job.path))?;
    let parent = output.parent().context("Preview directory is missing")?;
    fs::create_dir_all(parent).await.with_context(|| {
        format!(
            "Could not create preview cache directory {}",
            parent.display()
        )
    })?;
    match job.kind {
        MediaKind::Image => {
            let pixels = if job.variant == Variant::Large {
                "1600"
            } else {
                "480"
            };
            let mut destination = output.as_os_str().to_os_string();
            destination.push(format!("[Q={},strip]", profile.quality));
            run_media_tool(
                Command::new("vipsthumbnail")
                    .env("VIPS_CONCURRENCY", "1")
                    .args(["--size", pixels, "--output"])
                    .arg(destination)
                    .arg(TOOL_INPUT),
                &input,
            )
            .await
            .context("Could not render image preview")?;
            Ok(None)
        }
        MediaKind::Video => {
            let metadata = video_metadata(&input).await;
            let seconds = job
                .variant
                .video_frame_index()
                .zip(metadata.as_ref().and_then(video_duration))
                .map_or(0.0, |(frame, duration)| video_sample_times(duration)[frame]);
            render_video_frame_with_fallback(&input, profile, output, seconds).await?;
            Ok(metadata)
        }
    }
}

async fn render_video_frame_with_fallback(
    input: &File,
    profile: &Profile,
    output: &Path,
    seconds: f64,
) -> Result<()> {
    render_video_frame_retrying_empty(profile.format, seconds, output, |seconds| {
        render_video_frame(input, profile, output, seconds)
    })
    .await
}

async fn render_video_frame_retrying_empty<'a, F, Fut>(
    format: Format,
    seconds: f64,
    output: &'a Path,
    mut render: F,
) -> Result<()>
where
    F: FnMut(f64) -> Fut,
    Fut: std::future::Future<Output = Result<()>> + 'a,
{
    render(seconds).await?;
    if seconds > 0.0 && !video_frame_is_usable(format, output).await {
        // Some containers report a longer duration than the video track.
        render(0.0).await?;
    }
    Ok(())
}

async fn video_frame_is_usable(format: Format, output: &Path) -> bool {
    fs::read(output)
        .await
        .is_ok_and(|bytes| valid_rendered_frame(format, &bytes))
}

fn valid_rendered_frame(format: Format, bytes: &[u8]) -> bool {
    match format {
        Format::Jpeg => bytes.starts_with(&[0xff, 0xd8]) && bytes.ends_with(&[0xff, 0xd9]),
        Format::Webp => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP".as_slice()),
        Format::Avif => bytes.get(4..12) == Some(b"ftypavif".as_slice()),
    }
}

async fn render_video_frame(
    input: &File,
    profile: &Profile,
    output: &Path,
    seconds: f64,
) -> Result<()> {
    let mut command = Command::new("ffmpeg");
    command
        .args(["-nostdin", "-v", "error", "-ss"])
        .arg(format!("{seconds:.6}"))
        .args(["-threads", "1", "-i"])
        .arg(TOOL_INPUT)
        .args([
            "-map",
            "0:v:0",
            "-frames:v",
            "1",
            "-vf",
            "scale=480:480:force_original_aspect_ratio=decrease",
        ]);
    match profile.format {
        Format::Jpeg => {
            let scale = 2 + (100 - profile.quality) * 29 / 99;
            command
                .args(["-c:v", "mjpeg", "-q:v"])
                .arg(scale.to_string());
        }
        Format::Webp => {
            command
                .args(["-c:v", "libwebp", "-quality"])
                .arg(profile.quality.to_string());
        }
        Format::Avif => {
            let crf = (100 - profile.quality) * 63 / 99;
            command
                .args([
                    "-c:v",
                    "libaom-av1",
                    "-still-picture",
                    "1",
                    "-cpu-used",
                    "6",
                    "-pix_fmt",
                    "yuv420p",
                    "-b:v",
                    "0",
                    "-crf",
                ])
                .arg(crf.to_string());
        }
    }
    run_media_tool(command.args(["-threads", "1", "-y"]).arg(output), input)
        .await
        .context("Could not render video preview")?;
    Ok(())
}

async fn video_metadata(input: &File) -> Option<serde_json::Value> {
    run_media_tool(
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
            .arg(TOOL_INPUT),
        input,
    )
    .await
    .ok()
    .and_then(|output| serde_json::from_slice(&output).ok())
}

pub fn video_duration(metadata: &serde_json::Value) -> Option<f64> {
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

// The tools inherit the verified file as stdin and can reopen it for seeking.
const TOOL_INPUT: &str = "/proc/self/fd/0";

async fn run_media_tool(command: &mut Command, input: &File) -> Result<Vec<u8>> {
    command.stdin(Stdio::from(input.try_clone()?));
    run_tool(command).await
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
        maintain_once(&state, &mut last_clean).await;
        sleep(Duration::from_secs(60)).await;
    }
}

async fn maintain_once(state: &State, last_clean: &mut Option<tokio::time::Instant>) {
    if last_clean
        .is_none_or(|time: tokio::time::Instant| time.elapsed() >= Duration::from_secs(3600))
    {
        if let Err(error) = remove_expired_parts(state).await {
            tracing::warn!(%error, "Could not clean temporary preview files");
        }
        *last_clean = Some(tokio::time::Instant::now());
    }
    if let Err(error) = evict(state).await {
        tracing::warn!(%error, "Could not evict cached previews");
    }
    if let Err(error) = remove_retired_previews(state).await {
        tracing::warn!(%error, "Could not remove retired preview files");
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
            if [".part.jpg", ".part.webp", ".part.avif"]
                .iter()
                .any(|suffix| name.ends_with(suffix))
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

async fn remove_preview_file(
    state: &State,
    id: i64,
    version: i64,
    variant: Variant,
    suffix: &str,
) -> Result<()> {
    match fs::remove_file(preview_path(state, id, version, variant, suffix)).await {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

async fn remove_retired_previews(state: &State) -> Result<()> {
    loop {
        let mut tx = state.db.begin().await?;
        let retired = sqlx::query_as!(
            RetiredPreview,
            "SELECT media_id,version,variant AS \"variant: _\",file_suffix FROM retired_previews
             ORDER BY media_id,version,variant,file_suffix LIMIT 128 FOR UPDATE SKIP LOCKED"
        )
        .fetch_all(&mut *tx)
        .await?;
        if retired.is_empty() {
            return Ok(());
        }
        for item in retired {
            remove_preview_file(
                state,
                item.media_id,
                item.version,
                item.variant,
                &item.file_suffix,
            )
            .await?;
            sqlx::query!(
                "DELETE FROM retired_previews WHERE media_id=$1 AND version=$2 AND variant=$3 AND file_suffix=$4",
                item.media_id,
                item.version,
                item.variant as _,
                item.file_suffix
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
    }
}

async fn evict(state: &State) -> Result<()> {
    let mut transaction = state.db.begin().await?;
    let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1)")
        .bind(EVICT_LOCK)
        .fetch_one(&mut *transaction)
        .await?;
    if !locked {
        return Ok(());
    }
    let mut total: i64 = sqlx::query_scalar!(
        "SELECT COALESCE(sum(bytes),0)::bigint AS \"total!\" FROM cached_previews
         WHERE variant NOT IN ('grid','video-start')"
    )
    .fetch_one(&mut *transaction)
    .await?;
    let limit = i64::try_from(state.settings.cache_bytes).unwrap_or(i64::MAX);
    while total > limit {
        let batch: Vec<Cached> = sqlx::query_as!(
            Cached,
            "SELECT media_id,version,variant AS \"variant: _\",bytes,file_suffix FROM cached_previews
             WHERE variant NOT IN ('grid','video-start') ORDER BY touched LIMIT 128 FOR UPDATE SKIP LOCKED"
        )
        .fetch_all(&mut *transaction)
        .await?;
        if batch.is_empty() {
            break;
        }
        for item in batch {
            remove_preview_file(
                state,
                item.media_id,
                item.version,
                item.variant,
                &item.file_suffix,
            )
            .await?;
            sqlx::query!(
                "DELETE FROM cached_previews WHERE media_id=$1 AND version=$2 AND variant=$3",
                item.media_id,
                item.version,
                item.variant as _
            )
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
    use super::{
        Failure, Job, MediaKind, Variant, cached_path, failure_at_revision,
        render_video_frame_retrying_empty, run, supervise, video_duration, video_sample_times,
    };
    use crate::{Settings, State};
    use std::{
        cell::RefCell,
        path::{Path, PathBuf},
        sync::Arc,
        time::Duration,
    };

    pub(super) fn test_state(cache: PathBuf) -> State {
        let db = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://gallery@127.0.0.1/gallery")
            .expect("database URL");
        State {
            db,
            settings: Arc::new(Settings {
                source: PathBuf::from("/tmp/source"),
                mountinfo: None,
                cache,
                cache_bytes: 0,
                web: PathBuf::from("/tmp/web"),
                password: None,
                secure_cookie: false,
                scan_interval: Duration::ZERO,
                tag_script: None,
                scan_plugins_config: None,
                scan_plugins_only: false,
                scan_excludes: Vec::new(),
                trusted_proxies: Vec::new(),
                preview_overrides: Default::default(),
                workers: 1,
            }),
            mounts: Default::default(),
            login: Default::default(),
        }
    }

    #[tokio::test]
    async fn cached_paths_must_resolve_inside_the_cache() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("lichtwerk-media-{}", uuid::Uuid::new_v4()));
        let cache = root.join("cache");
        std::fs::create_dir_all(&cache)?;
        let outside = root.join("outside.jpg");
        std::fs::write(&outside, b"outside")?;
        let inside = cache.join("inside.jpg");
        std::fs::write(&inside, b"inside")?;
        let state = test_state(cache);
        assert!(cached_path(&state, &outside).await.is_none());
        assert_eq!(
            cached_path(&state, &inside).await,
            Some(tokio::fs::canonicalize(&inside).await?)
        );
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[tokio::test]
    async fn supervising_workers_reports_worker_exit_and_panics() {
        let tasks = tokio::task::JoinSet::new();
        let error = supervise(tasks).await.expect_err("empty worker set");
        assert!(error.to_string().contains("Preview worker exited"));
        let mut tasks = tokio::task::JoinSet::new();
        tasks.spawn(async {
            panic!("worker crashed");
        });
        let error = supervise(tasks).await.expect_err("panicked worker");
        assert!(error.to_string().contains("panicked"), "{error}");
    }

    #[tokio::test]
    async fn run_reports_cache_creation_failure() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("lichtwerk-media-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root)?;
        let cache = root.join("cache");
        std::fs::write(&cache, b"not a directory")?;
        let error = run(test_state(cache)).await.expect_err("cache error");
        assert!(
            format!("{error:#}").contains("Could not create preview cache"),
            "{error:#}"
        );
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[tokio::test]
    async fn retries_only_a_positive_seek_without_a_usable_frame() -> anyhow::Result<()> {
        const FRAME: &[u8] = b"RIFF\x04\x00\x00\x00WEBP";

        async fn render(
            output: &Path,
            seconds: f64,
            first: &[u8],
        ) -> anyhow::Result<(Vec<f64>, Vec<u8>)> {
            let calls = RefCell::new(Vec::new());
            render_video_frame_retrying_empty(super::Format::Webp, seconds, output, |seconds| {
                calls.borrow_mut().push(seconds);
                let bytes = if calls.borrow().len() == 1 {
                    first
                } else {
                    FRAME
                };
                std::fs::write(output, bytes).expect("write frame");
                std::future::ready(Ok::<(), anyhow::Error>(()))
            })
            .await?;
            Ok((calls.into_inner(), std::fs::read(output)?))
        }

        let root = std::env::temp_dir().join(format!("lichtwerk-frame-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root)?;
        let output = root.join("frame.webp");

        let (calls, bytes) = render(&output, 30.0, b"").await?;
        assert_eq!(calls, [30.0, 0.0]);
        assert_eq!(bytes, FRAME);

        let (calls, bytes) = render(&output, 30.0, b"\0\0\0\0\xf8\xff\xff\xff").await?;
        assert_eq!(calls, [30.0, 0.0]);
        assert_eq!(bytes, FRAME);

        let (calls, bytes) = render(&output, 30.0, FRAME).await?;
        assert_eq!(calls, [30.0]);
        assert_eq!(bytes, FRAME);

        let (calls, bytes) = render(&output, 0.0, b"").await?;
        assert_eq!(calls, [0.0]);
        assert!(bytes.is_empty());

        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn failure_policy_consumes_an_attempt_only_for_a_live_source() {
        let job = test_job(2);
        let error = anyhow::Error::new(std::io::Error::other("render failed"))
            .context("Could not render video preview");

        let online = Failure::recorded(&job, true, &error);
        assert_eq!(online.attempts, 3);
        assert_eq!(online.delay, 45.0);
        assert_eq!(
            online.error.as_deref(),
            Some("Could not render video preview: render failed")
        );

        let offline = Failure::recorded(&job, false, &error);
        assert_eq!(offline.attempts, 2);
        assert_eq!(offline.delay, 45.0);
    }

    #[test]
    fn stale_revision_resets_a_recorded_failure_and_current_revision_keeps_it() {
        let job = test_job(2);
        let error = anyhow::anyhow!("render failed");

        let current = failure_at_revision(Some(Failure::recorded(&job, true, &error)), true);
        assert_eq!(current.attempts, 3);
        assert_eq!(current.error.as_deref(), Some("render failed"));
        assert_eq!(current.delay, 45.0);

        let stale = failure_at_revision(Some(Failure::recorded(&job, true, &error)), false);
        assert_eq!(
            (stale.attempts, stale.error.as_deref(), stale.delay),
            (0, None, 0.0)
        );

        let missing = failure_at_revision(None, true);
        assert_eq!(
            (missing.attempts, missing.error.as_deref(), missing.delay),
            (0, None, 0.0)
        );
    }

    #[test]
    fn failure_policy_truncates_long_messages_and_resets_on_profile_change() {
        let job = test_job(1);
        let error = anyhow::anyhow!("{}", "x".repeat(600));
        let recorded = Failure::recorded(&job, true, &error);
        assert_eq!(recorded.error.as_deref().map(str::len), Some(500));

        let reset = Failure::reset();
        assert_eq!(
            (reset.attempts, reset.error.as_deref(), reset.delay),
            (0, None, 0.0)
        );
    }

    fn test_job(attempts: i16) -> Job {
        Job {
            media_id: 1,
            version: 1,
            variant: Variant::Grid,
            attempts,
            path: "Ada/Trip/2.jpg".into(),
            kind: MediaKind::Image,
        }
    }

    #[test]
    fn validates_rendered_frame_headers_by_format() {
        use super::{Format, valid_rendered_frame};

        assert!(valid_rendered_frame(
            Format::Webp,
            b"RIFF\x04\x00\x00\x00WEBP"
        ));
        assert!(!valid_rendered_frame(
            Format::Webp,
            b"\0\0\0\0\xf8\xff\xff\xff"
        ));
        assert!(!valid_rendered_frame(Format::Webp, b"RIFF\0\0\0\0"));
        assert!(valid_rendered_frame(
            Format::Jpeg,
            &[0xff, 0xd8, 0xff, 0x00, 0xff, 0xd9]
        ));
        assert!(!valid_rendered_frame(
            Format::Jpeg,
            &[0xff, 0xd8, 0xff, 0x00]
        ));
        assert!(valid_rendered_frame(Format::Avif, b"\0\0\0\x20ftypavif"));
        assert!(!valid_rendered_frame(Format::Avif, b"\0\0\0\x20ftypisom"));
    }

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
