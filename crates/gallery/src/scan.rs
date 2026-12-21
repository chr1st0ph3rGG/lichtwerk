mod plugin;

use crate::State;
use anyhow::{Context, Result, ensure};
use plugin::{Tag, TagScripts};
use sqlx::{Connection, PgConnection, types::Json};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Component, Path},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant, UNIX_EPOCH},
};
use tokio::{
    fs,
    time::{sleep, timeout},
};

const SCAN_LOCK: i64 = 709_470_041;
const BATCH: usize = 256;
const MOUNT_CACHE_TTL: Duration = Duration::from_secs(5);

type Mounts = BTreeMap<String, String>;

struct Slot<V> {
    value: Mutex<Option<(Instant, V)>>,
    flight: tokio::sync::Mutex<()>,
}

impl<V> Default for Slot<V> {
    fn default() -> Self {
        Self {
            value: Mutex::new(None),
            flight: tokio::sync::Mutex::new(()),
        }
    }
}

impl<V: Clone> Slot<V> {
    fn fresh(&self) -> Option<V> {
        let value = self.value.lock().unwrap_or_else(PoisonError::into_inner);
        value
            .as_ref()
            .filter(|(at, _)| at.elapsed() < MOUNT_CACHE_TTL)
            .map(|(_, value)| value.clone())
    }

    fn store(&self, value: V) {
        *self.value.lock().unwrap_or_else(PoisonError::into_inner) = Some((Instant::now(), value));
    }

    fn clear(&self) {
        *self.value.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

type Probe = Result<(), String>;
type MediaProbes = Mutex<HashMap<String, Arc<Slot<Probe>>>>;

/// Short-lived cache for filesystem probes on request paths. Successful scans
/// and setup checks observe the live filesystem and invalidate it.
#[derive(Clone, Default)]
pub(crate) struct MountCache {
    source: Arc<Slot<Probe>>,
    mounts: Arc<Slot<Result<Mounts, String>>>,
    media: Arc<MediaProbes>,
}

impl MountCache {
    pub(crate) fn invalidate(&self) {
        self.source.clear();
        self.mounts.clear();
        self.media
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

async fn probe_source(state: &State) -> Result<()> {
    let _ = timeout(Duration::from_secs(5), fs::read_dir(&state.settings.source))
        .await
        .context("Opening the media directory timed out")?
        .context("Media directory is unavailable")?;
    Ok(())
}

pub async fn check_source(state: &State) -> Result<()> {
    if let Some(result) = state.mounts.source.fresh() {
        return result.map_err(anyhow::Error::msg);
    }
    let _flight = state.mounts.source.flight.lock().await;
    if let Some(result) = state.mounts.source.fresh() {
        return result.map_err(anyhow::Error::msg);
    }
    let result = probe_source(state).await;
    state.mounts.source.store(
        result
            .as_ref()
            .map(|_| ())
            .map_err(|error| format!("{error:#}")),
    );
    result
}

fn mount_names(mountinfo: &[u8], root: &Path) -> Vec<String> {
    let mut names = Vec::new();
    for line in mountinfo.split(|byte| *byte == b'\n') {
        let Some(target) = line.split(|byte| *byte == b' ').nth(4) else {
            continue;
        };
        let Ok(target) = std::str::from_utf8(target) else {
            continue;
        };
        // mountinfo escapes whitespace and backslashes in path fields.
        let target = target
            .replace(r"\040", " ")
            .replace(r"\011", "\t")
            .replace(r"\012", "\n")
            .replace(r"\134", "\\");
        let target = Path::new(&target);
        if target.parent() == Some(root)
            && let Some(name) = target.file_name().and_then(|name| name.to_str())
        {
            names.push(name.to_owned());
        }
    }
    names.sort_unstable();
    names.dedup();
    names
}

async fn directory_identity(state: &State, name: &str) -> Result<String> {
    let path = safe_path(state, name).await?;
    tokio::task::spawn_blocking(move || {
        let directory = std::fs::File::open(path)?;
        let metadata = rustix::fs::fstat(&directory)?;
        ensure!(
            rustix::fs::FileType::from_raw_mode(metadata.st_mode)
                == rustix::fs::FileType::Directory,
            "Media mount is not a directory"
        );
        let filesystem = rustix::fs::fstatvfs(&directory)?;
        Ok(format!("{:x}:{:x}", filesystem.f_fsid, metadata.st_ino))
    })
    .await?
}

async fn discover_mounts(state: &State) -> Result<Mounts> {
    timeout(Duration::from_secs(5), async {
        let root = fs::canonicalize(&state.settings.source)
            .await
            .context("Media directory is unavailable")?;
        let mountinfo = if cfg!(target_os = "linux") {
            fs::read("/proc/self/mountinfo").await?
        } else {
            Vec::new()
        };
        #[cfg(test)]
        let mountinfo = if let Some(path) = &state.settings.mountinfo {
            fs::read(path).await?
        } else {
            mountinfo
        };
        let mut names = mount_names(&mountinfo, &root);
        if names.is_empty() {
            names.push(String::new());
        }
        let mut mounts = Mounts::new();
        for name in names {
            let identity = directory_identity(state, &name)
                .await
                .with_context(|| format!("Media mount is unavailable: {}", mount_label(&name)))?;
            mounts.insert(name, identity);
        }
        Ok(mounts)
    })
    .await
    .context("Checking media mounts timed out")?
}

fn mount_label(name: &str) -> &str {
    if name.is_empty() {
        "/media/originals"
    } else {
        name
    }
}

fn verify_mounts(expected: &Mounts, mounts: &Mounts) -> Result<()> {
    for (name, identity) in expected {
        let actual = mounts
            .get(name)
            .with_context(|| format!("Media mount is unavailable: {}", mount_label(name)))?;
        ensure!(
            actual == identity,
            "Media mount has changed: {}",
            mount_label(name)
        );
    }
    Ok(())
}

async fn check_mounts(state: &State, expected: &Mounts) -> Result<Mounts> {
    let mounts = discover_mounts(state).await?;
    verify_mounts(expected, &mounts)?;
    Ok(mounts)
}

async fn cached_discover_mounts(state: &State) -> Result<Mounts> {
    if let Some(result) = state.mounts.mounts.fresh() {
        return result.map_err(anyhow::Error::msg);
    }
    let _flight = state.mounts.mounts.flight.lock().await;
    if let Some(result) = state.mounts.mounts.fresh() {
        return result.map_err(anyhow::Error::msg);
    }
    let result = discover_mounts(state).await;
    state.mounts.mounts.store(
        result
            .as_ref()
            .map(Clone::clone)
            .map_err(|error| format!("{error:#}")),
    );
    result
}

async fn cached_check_mounts(state: &State, expected: &Mounts) -> Result<Mounts> {
    let mounts = cached_discover_mounts(state).await?;
    verify_mounts(expected, &mounts)?;
    Ok(mounts)
}

async fn configured_mounts<'e>(
    db: impl sqlx::PgExecutor<'e>,
) -> sqlx::Result<Option<Json<Mounts>>> {
    sqlx::query_scalar!("SELECT mounts AS \"mounts: Json<Mounts>\" FROM gallery_setup",)
        .fetch_optional(db)
        .await
}

pub async fn check_media_source(state: &State, path: &str) -> Result<()> {
    let name = path.split('/').next().unwrap_or_default().to_owned();
    let slot = {
        let mut media = state
            .mounts
            .media
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        media.entry(name).or_default().clone()
    };
    if let Some(result) = slot.fresh() {
        return result.map_err(anyhow::Error::msg);
    }
    let _flight = slot.flight.lock().await;
    if let Some(result) = slot.fresh() {
        return result.map_err(anyhow::Error::msg);
    }
    let result = check_media_source_live(state, path).await;
    slot.store(
        result
            .as_ref()
            .map(|_| ())
            .map_err(|error| format!("{error:#}")),
    );
    result
}

pub async fn check_media_source_live(state: &State, path: &str) -> Result<()> {
    let first = path.split('/').next().unwrap_or_default();
    // The mount keys are verified by the WHERE clauses, so the identities
    // are never NULL and the COALESCE only satisfies compile-time checks.
    let mount = sqlx::query!(
        "SELECT '' AS \"name!\", COALESCE(mounts->>'' ,'') AS \"identity!\" FROM gallery_setup WHERE mounts ? ''
         UNION ALL SELECT $1, COALESCE(mounts->>$1,'') FROM gallery_setup WHERE mounts ? $1",
        first
    )
    .fetch_optional(&state.db)
    .await?;
    let mount = mount.context("Media mount has not been verified by a scan")?;
    let (name, expected) = (mount.name, mount.identity);
    let actual = timeout(Duration::from_secs(5), directory_identity(state, &name))
        .await
        .context("Checking the media mount timed out")??;
    ensure!(
        actual == expected,
        "Media mount has changed: {}",
        mount_label(&name)
    );
    Ok(())
}

pub async fn is_configured<'e>(db: impl sqlx::PgExecutor<'e>) -> sqlx::Result<bool> {
    sqlx::query_scalar!("SELECT EXISTS(SELECT 1 FROM gallery_setup) AS \"configured!\"")
        .fetch_one(db)
        .await
}

async fn is_due<'e>(db: impl sqlx::PgExecutor<'e>, interval: Duration) -> sqlx::Result<bool> {
    sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM scans WHERE state IN ('queued','running'))
          OR ($1::double precision > 0 AND COALESCE(
               (SELECT EXTRACT(epoch FROM now() - max(finished_at))::double precision FROM scans),
               $1) >= $1) AS \"due!\"",
        interval.as_secs_f64()
    )
    .fetch_one(db)
    .await
}

pub async fn setup_mounts(state: &State) -> Result<Mounts> {
    let expected = configured_mounts(&state.db)
        .await?
        .map(|mounts| mounts.0)
        .unwrap_or_default();
    let result = check_mounts(state, &expected).await;
    state.mounts.invalidate();
    result
}

pub async fn complete_setup(state: &State, mounts: &Mounts) -> sqlx::Result<()> {
    let mut tx = state.db.begin().await?;
    let inserted = sqlx::query!(
        "INSERT INTO gallery_setup(mounts) VALUES ($1) ON CONFLICT(singleton) DO NOTHING",
        Json(mounts) as _
    )
    .execute(&mut *tx)
    .await?;

    if inserted.rows_affected() != 0 {
        // Record setup and queue its first job together, even in manual scan mode.
        queue(&mut *tx).await?;
    }
    tx.commit().await?;
    state.mounts.invalidate();
    Ok(())
}

pub async fn queue<'e>(db: impl sqlx::PgExecutor<'e>) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        "INSERT INTO scans DEFAULT VALUES
         ON CONFLICT ((1)) WHERE state IN ('queued','running')
         DO UPDATE SET state = scans.state RETURNING id",
    )
    .fetch_one(db)
    .await
}

pub async fn run(state: State) -> Result<()> {
    loop {
        if let Err(error) = tick(&state).await {
            tracing::error!(%error, "Indexer");
        }
        sleep(Duration::from_secs(2)).await;
    }
}

pub(crate) async fn tick(state: &State) -> Result<()> {
    if !is_configured(&state.db).await? {
        return Ok(());
    }
    // Check for pending work over the pool before detaching: a detached
    // connection is closed afterwards to release the advisory lock, so
    // probing the lock on every tick would force the pool to rebuild a
    // connection every two seconds even while idle.
    if !is_due(&state.db, state.settings.scan_interval).await? {
        return Ok(());
    }
    let mut connection = state.db.acquire().await?.detach();
    let locked: bool =
        sqlx::query_scalar!("SELECT pg_try_advisory_lock($1) AS \"locked!\"", SCAN_LOCK)
            .fetch_one(&mut connection)
            .await?;
    if !locked {
        return Ok(());
    }
    let mut active: Option<i64> =
        sqlx::query_scalar!("SELECT id FROM scans WHERE state IN ('queued','running')")
            .fetch_optional(&mut connection)
            .await?;
    if active.is_none() && !state.settings.scan_interval.is_zero() {
        let age: Option<f64> = sqlx::query_scalar!(
            "SELECT EXTRACT(epoch FROM now() - max(finished_at))::double precision FROM scans",
        )
        .fetch_one(&mut connection)
        .await?;
        if age.is_none_or(|value| value >= state.settings.scan_interval.as_secs_f64()) {
            active = Some(queue(&mut connection).await?);
        }
    }
    if let Some(id) = active {
        let result = scan(state, &mut connection, id).await;
        state.mounts.invalidate();
        if let Err(error) = result {
            if error.downcast_ref::<sqlx::Error>().is_some() {
                return Err(error);
            }
            tracing::warn!(id, %error, "Media scan failed");
            sqlx::query!(
                "WITH discarded AS (DELETE FROM scan_dirs WHERE scan_id=$1),
                  discarded_covers AS (DELETE FROM scan_lua_covers WHERE scan_id=$1),
                  discarded_descriptions AS (DELETE FROM scan_lua_descriptions WHERE scan_id=$1)
             UPDATE scans SET state='failed', error=$2, finished_at=now() WHERE id=$1",
                id,
                format!("{error:#}")
            )
            .execute(&mut connection)
            .await?;
        }
    }
    Ok(())
}

async fn scan(state: &State, connection: &mut PgConnection, id: i64) -> Result<()> {
    let expected = configured_mounts(&mut *connection)
        .await?
        .map(|mounts| mounts.0)
        .unwrap_or_default();
    let mounts = check_mounts(state, &expected).await?;
    let roots: Vec<_> = mounts.keys().cloned().collect();
    let mounted_roots = !mounts.contains_key("");
    // Persist the mount layout and initial directories together for interrupted scans.
    sqlx::query!(
        "WITH started AS (
           UPDATE scans SET state='running', source_mounts=$2 WHERE id=$1 AND state='queued' RETURNING id
         )
         INSERT INTO scan_dirs (scan_id,path) SELECT id,unnest($3::text[]) FROM started",
        id,
        Json(&mounts) as _,
        &roots
    )
    .execute(&mut *connection)
    .await?;
    let pinned: Option<Json<Mounts>> = sqlx::query_scalar!(
        "SELECT source_mounts AS \"source_mounts: Json<Mounts>\" FROM scans WHERE id=$1",
        id
    )
    .fetch_one(&mut *connection)
    .await?;
    ensure!(
        pinned.as_ref().map(|value| &value.0) == Some(&mounts),
        "Media mounts changed during an interrupted scan. Start a new scan."
    );

    let scripts = TagScripts::load(
        state.settings.scan_plugins_config.as_deref(),
        state.settings.tag_script.as_deref(),
        &state.settings.source,
    )
    .await?;
    let pinned = sqlx::query!(
        "UPDATE scans SET lua_revision=COALESCE(lua_revision,$2)
         WHERE id=$1 AND (lua_revision IS NULL OR lua_revision=$2)",
        id,
        &scripts.revision
    )
    .execute(&mut *connection)
    .await?;
    ensure!(
        pinned.rows_affected() == 1,
        "Scan plugins changed during an interrupted scan. Start a new scan."
    );
    let script = scripts.active().then_some(&scripts);
    while let Some(path) = sqlx::query_scalar!(
        "SELECT path FROM scan_dirs WHERE scan_id=$1 ORDER BY path LIMIT 1",
        id
    )
    .fetch_optional(&mut *connection)
    .await?
    {
        let name = if mounted_roots {
            path.split('/').next().unwrap_or_default()
        } else {
            ""
        };
        let identity = timeout(Duration::from_secs(5), directory_identity(state, name))
            .await
            .context("Checking the media mount timed out")??;
        ensure!(
            mounts.get(name) == Some(&identity),
            "Media mount has changed: {}",
            mount_label(name)
        );
        visit(state, connection, id, &path, mounted_roots, script)
            .await
            .with_context(|| format!("Could not finish scanning directory {path}"))?;
    }
    let mut tx = connection.begin().await?;
    if let Some(script) = script {
        publish_lua_covers(&mut tx, id, script).await?;
    }
    ensure!(
        discover_mounts(state).await? == mounts,
        "Media mounts changed during the scan. Start a new scan."
    );
    // Unseen files are only marked unavailable: rows and assignments remain so
    // a file returning to the same path regains them.
    sqlx::query!(
        "WITH missing AS (UPDATE media SET available=false WHERE available AND last_scan<>$1),
              clear_covers AS (DELETE FROM scan_lua_covers WHERE scan_id=$1),
              descriptions AS (
                DELETE FROM scan_lua_descriptions WHERE scan_id=$1 RETURNING tag_id,description
              ),
              publish_descriptions AS (
                UPDATE tags t SET lua_description=NULLIF(d.description,'') FROM descriptions d WHERE t.id=d.tag_id
              ),
              remember_mounts AS (UPDATE gallery_setup SET mounts=$2)
         UPDATE scans SET state='done', finished_at=now() WHERE id=$1",
        id,
        Json(&mounts) as _
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

async fn publish_lua_covers(
    connection: &mut PgConnection,
    scan: i64,
    script: &TagScripts,
) -> Result<()> {
    let mut after = 0i64;
    loop {
        let rows = sqlx::query!(
            // The LEFT JOIN can leave m.id NULL; sqlx nullability inference
            // misses outer joins, so the "media_id?" override is required.
            "SELECT c.tag_id,c.path,m.id AS \"media_id?\" FROM scan_lua_covers c
             LEFT JOIN media m ON m.path=c.path AND m.last_scan=$1 AND m.available AND m.kind='image'
             WHERE c.scan_id=$1 AND c.tag_id>$2 ORDER BY c.tag_id LIMIT 128",
            scan,
            after
        )
        .fetch_all(&mut *connection)
        .await?;
        if rows.is_empty() {
            break;
        }
        for row in rows {
            let (tag, path, media) = (row.tag_id, row.path, row.media_id);
            let image = if media.is_none() {
                let context = format!("Could not read Lua cover {path}");
                Some(script.cover_image(path).await.with_context(|| context)?)
            } else {
                None
            };
            sqlx::query!(
                "INSERT INTO tag_covers(tag_id,lua_media_id,lua_image) VALUES($1,$2,$3)
                 ON CONFLICT(tag_id) DO UPDATE SET lua_media_id=excluded.lua_media_id,lua_image=excluded.lua_image",
                tag,
                media,
                image
            )
            .execute(&mut *connection)
            .await?;
            after = tag;
        }
    }
    Ok(())
}

struct FileEntry {
    path: String,
    name: String,
    kind: &'static str,
    bytes: i64,
    modified: i64,
    lua_tags: Option<Vec<Tag>>,
}

pub fn kind(name: &str) -> Option<&'static str> {
    let extension = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
    match extension.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "avif" | "heic" | "heif" | "tif" | "tiff"
        | "bmp" => Some("image"),
        "mp4" | "m4v" | "mov" | "webm" | "mkv" | "avi" | "wmv" | "mpg" | "mpeg" | "mts" => {
            Some("video")
        }
        _ => None,
    }
}

async fn visit(
    state: &State,
    connection: &mut PgConnection,
    id: i64,
    path: &str,
    mounted_roots: bool,
    script: Option<&TagScripts>,
) -> Result<()> {
    let (person_id, album_id) = classify(connection, path, mounted_roots).await?;
    let mut entries = if path.is_empty() {
        fs::read_dir(&state.settings.source).await?
    } else {
        fs::read_dir(safe_path(state, path).await?).await?
    };
    let mut files = Vec::with_capacity(BATCH);
    let mut directories = Vec::with_capacity(BATCH);
    let mut count = 0i64;

    while let Some(entry) = entries.next_entry().await? {
        let entry_type = entry.file_type().await?;
        if !entry_type.is_dir() && !entry_type.is_file() {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else {
            tracing::warn!(
                directory = path,
                "Skipped a source entry with a non-UTF-8 name"
            );
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        if entry_type.is_dir() {
            let relative = if path.is_empty() {
                name
            } else {
                format!("{path}/{name}")
            };
            directories.push(relative);
        } else if let Some(kind) = kind(&name) {
            let metadata = entry.metadata().await?;
            let time = metadata.modified()?;
            let nanos = match time.duration_since(UNIX_EPOCH) {
                Ok(value) => value.as_nanos() as i128,
                Err(error) => -(error.duration().as_nanos() as i128),
            };
            let relative = if path.is_empty() {
                name.clone()
            } else {
                format!("{path}/{name}")
            };
            let lua_tags = match script {
                Some(script) => Some(
                    script
                        .tags(&relative, &name, kind)
                        .await
                        .with_context(|| format!("Could not evaluate Lua tags for {relative}"))?,
                ),
                None => None,
            };
            files.push(FileEntry {
                path: relative,
                name,
                kind,
                bytes: i64::try_from(metadata.len())?,
                modified: i64::try_from(nanos)?,
                lua_tags,
            });
            count += 1;
        }
        if files.len() == BATCH || directories.len() == BATCH {
            flush(connection, id, person_id, album_id, &files, &directories).await?;
            files.clear();
            directories.clear();
        }
    }
    flush(connection, id, person_id, album_id, &files, &directories).await?;
    sqlx::query!(
        "WITH removed AS (DELETE FROM scan_dirs WHERE scan_id=$1 AND path=$2 RETURNING scan_id)
         UPDATE scans SET files=files+$3,directories=directories+1 WHERE id IN (SELECT scan_id FROM removed)",
        id,
        path,
        count
    )
    .execute(connection)
    .await?;
    Ok(())
}

async fn classify(
    connection: &mut PgConnection,
    path: &str,
    mounted_roots: bool,
) -> Result<(Option<i64>, Option<i64>)> {
    let relative = if mounted_roots {
        path.split_once('/').map_or("", |(_, relative)| relative)
    } else {
        path
    };
    if relative.is_empty() {
        return Ok((None, None));
    }
    let mut names = relative.split('/');
    let person = names.next().context("Person directory is missing")?;
    // Lowercase tag keys merge folders such as "Anna" and "anna" into one
    // person. The no-op update makes RETURNING return existing IDs too; it
    // rewrites person and album rows on every scan, which is acceptable for the
    // small tags table.
    let person_id = sqlx::query_scalar!(
        "INSERT INTO tags(namespace,name,tag_key) VALUES('person',$1,$2) ON CONFLICT(namespace,tag_key) DO UPDATE SET tag_key=excluded.tag_key RETURNING id",
        person,
        format!("name:{}", person.to_lowercase())
    )
    .fetch_one(&mut *connection)
    .await?;
    let Some(album) = names.next() else {
        return Ok((Some(person_id), None));
    };
    let album_end = path.len() - relative.len() + person.len() + 1 + album.len();
    let album_id = sqlx::query_scalar!(
        "INSERT INTO tags(namespace,tag_key,source_path,name,source_person_id) VALUES('album','path:'||$1,$1,$2,$3)
         ON CONFLICT(namespace,tag_key) DO UPDATE SET tag_key=excluded.tag_key RETURNING id",
        &path[..album_end],
        album,
        person_id
    )
    .fetch_one(&mut *connection)
    .await?;
    sqlx::query!(
        "INSERT INTO tag_links(owner_tag_id,tag_id,imported) VALUES($1,$2,true) ON CONFLICT DO NOTHING",
        album_id,
        person_id
    )
    .execute(connection)
    .await?;
    Ok((Some(person_id), Some(album_id)))
}

async fn flush(
    connection: &mut PgConnection,
    scan: i64,
    person: Option<i64>,
    album: Option<i64>,
    files: &[FileEntry],
    directories: &[String],
) -> Result<()> {
    if !directories.is_empty() {
        sqlx::query!(
            "INSERT INTO scan_dirs SELECT $1,unnest($2::text[]) ON CONFLICT DO NOTHING",
            scan,
            directories
        )
        .execute(&mut *connection)
        .await?;
    }
    if files.is_empty() {
        return Ok(());
    }
    let paths: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
    let names: Vec<String> = files.iter().map(|file| file.name.clone()).collect();
    let kinds: Vec<String> = files.iter().map(|file| file.kind.to_string()).collect();
    let sizes: Vec<_> = files.iter().map(|file| file.bytes).collect();
    let keys: Vec<_> = files
        .iter()
        .map(|file| crate::filename::sort_key(&file.name))
        .collect();
    let times: Vec<_> = files.iter().map(|file| file.modified).collect();
    sqlx::query!(
        "WITH imported AS (
           INSERT INTO media(path,name,kind,size,modified_ns,filename_order,person_id,album_id,last_scan)
           SELECT path,name,kind,size,mtime,filename_order,$7,$8,$9
           FROM unnest($1::text[],$2::text[],$3::text[],$4::bigint[],$5::bigint[],$6::bytea[]) AS source(path,name,kind,size,mtime,filename_order)
           ON CONFLICT(path) DO UPDATE SET
             version=media.version+CASE WHEN (media.size,media.modified_ns)<>(excluded.size,excluded.modified_ns) THEN 1 ELSE 0 END,
             video_metadata=CASE WHEN (media.size,media.modified_ns)<>(excluded.size,excluded.modified_ns)
                                 THEN NULL ELSE media.video_metadata END,
             size=excluded.size, modified_ns=excluded.modified_ns, last_scan=excluded.last_scan, available=true
           RETURNING id,version,kind
         ), memberships AS (
           INSERT INTO media_tags(media_id,tag_id,imported)
           SELECT id,t.tag,true FROM imported CROSS JOIN (VALUES ($7::bigint),($8::bigint)) t(tag)
           WHERE t.tag IS NOT NULL ON CONFLICT DO NOTHING
         ), obsolete AS (
           DELETE FROM previews p USING imported i WHERE p.media_id=i.id AND p.version<>i.version
         )
         INSERT INTO previews (media_id,version,variant)
         SELECT id,version,CASE WHEN kind='video' THEN 'video-start' ELSE 'grid' END FROM imported i
         WHERE NOT EXISTS (SELECT 1 FROM media m WHERE m.id=i.id AND m.version=i.version)
         ON CONFLICT DO NOTHING",
        &paths,
        &names,
        &kinds,
        &sizes,
        &times,
        &keys,
        person,
        album,
        scan
    )
    .execute(&mut *connection)
    .await?;
    if files[0].lua_tags.is_some() {
        apply_lua_tags(connection, scan, files).await?;
    }
    Ok(())
}

async fn apply_lua_tags(
    connection: &mut PgConnection,
    scan: i64,
    files: &[FileEntry],
) -> sqlx::Result<()> {
    #[derive(serde::Serialize)]
    struct Assignment<'a> {
        path: &'a str,
        #[serde(flatten)]
        tag: &'a Tag,
    }

    let paths: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
    let assignments: Vec<_> = files
        .iter()
        .flat_map(|file| {
            file.lua_tags.iter().flatten().map(|tag| Assignment {
                path: &file.path,
                tag,
            })
        })
        .collect();
    sqlx::query!(
        "WITH input AS (
           SELECT * FROM jsonb_to_recordset($2::jsonb) AS a(path text,namespace text,name text,key text,image text,description text,plugin_priority integer)
         ), tags_written AS (
           INSERT INTO tags(namespace,name,tag_key)
           SELECT DISTINCT ON (namespace,key) namespace,name,key FROM input
           ORDER BY namespace,key,name COLLATE \"C\"
           ON CONFLICT(namespace,tag_key) DO UPDATE SET tag_key=excluded.tag_key
           RETURNING id,namespace,tag_key
         ), desired AS (
           SELECT DISTINCT m.id AS media_id,t.id AS tag_id FROM input a
           JOIN media m ON m.path=a.path JOIN tags_written t ON (t.namespace,t.tag_key)=(a.namespace,a.key)
         ), covers AS (
           INSERT INTO scan_lua_covers(scan_id,tag_id,path,plugin_priority)
           SELECT DISTINCT ON (t.id) $3,t.id,a.image,a.plugin_priority FROM input a
           JOIN tags_written t ON (t.namespace,t.tag_key)=(a.namespace,a.key)
           WHERE a.image IS NOT NULL ORDER BY t.id,a.plugin_priority DESC,a.image COLLATE \"C\"
           ON CONFLICT(scan_id,tag_id) DO UPDATE SET path=excluded.path, plugin_priority=excluded.plugin_priority
             WHERE excluded.plugin_priority>scan_lua_covers.plugin_priority OR
               (excluded.plugin_priority=scan_lua_covers.plugin_priority AND
                excluded.path COLLATE \"C\"<scan_lua_covers.path COLLATE \"C\")
         ), descriptions AS (
           INSERT INTO scan_lua_descriptions(scan_id,tag_id,description,plugin_priority)
           SELECT DISTINCT ON (t.id) $3,t.id,a.description,a.plugin_priority FROM input a
           JOIN tags_written t ON (t.namespace,t.tag_key)=(a.namespace,a.key)
           WHERE a.description IS NOT NULL
           ORDER BY t.id,a.plugin_priority DESC,a.description COLLATE \"C\"
           ON CONFLICT(scan_id,tag_id) DO UPDATE SET
             description=excluded.description, plugin_priority=excluded.plugin_priority
             WHERE excluded.plugin_priority>scan_lua_descriptions.plugin_priority OR
               (excluded.plugin_priority=scan_lua_descriptions.plugin_priority AND
                excluded.description COLLATE \"C\"<scan_lua_descriptions.description COLLATE \"C\")
         ), stale AS (
           DELETE FROM media_tags mt USING media m
           WHERE mt.media_id=m.id AND m.path=ANY($1) AND mt.lua_managed
           AND NOT EXISTS (SELECT 1 FROM desired d WHERE (d.media_id,d.tag_id)=(mt.media_id,mt.tag_id))
         )
         INSERT INTO media_tags(media_id,tag_id,imported,lua_managed)
         SELECT media_id,tag_id,true,true FROM desired ON CONFLICT DO NOTHING",
        &paths,
        sqlx::types::Json(assignments) as _,
        scan
    )
    .execute(connection)
    .await?;
    Ok(())
}

pub async fn safe_path(state: &State, relative: &str) -> Result<std::path::PathBuf> {
    // Clone the shared source root into a mutable PathBuf so each validated
    // relative component can be pushed and returned.
    let mut path = state.settings.source.clone();
    for component in Path::new(relative).components() {
        let Component::Normal(name) = component else {
            anyhow::bail!("Invalid relative media path")
        };
        path.push(name);
        ensure!(
            !fs::symlink_metadata(&path).await?.is_symlink(),
            "Symbolic link in media path"
        );
    }
    Ok(path)
}

pub async fn status(state: &State) -> Result<serde_json::Value> {
    let row =
        sqlx::query!("SELECT id,state,files,directories,error FROM scans ORDER BY id DESC LIMIT 1")
            .fetch_optional(&state.db)
            .await?;
    let mut status = row.map_or_else(
        || serde_json::json!({"state":"idle"}),
        |row| {
            serde_json::json!({
                "id":row.id, "state":row.state, "files":row.files,
                "directories":row.directories, "error":row.error
            })
        },
    );
    let expected = configured_mounts(&state.db).await?;
    status["setup_complete"] = expected.is_some().into();
    status["source_online"] =
        cached_check_mounts(state, &expected.map(|mounts| mounts.0).unwrap_or_default())
            .await
            .is_ok()
            .into();
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::{kind, mount_names};
    use std::path::Path;

    #[test]
    fn finds_only_direct_mounts_and_decodes_mountinfo_paths() {
        let mounts = br"10 1 0:1 / /media/originals ro - ext4 /dev/one ro
11 10 0:2 / /media/originals/m1 ro - ext4 /dev/one ro
12 10 0:3 / /media/originals/with\040space\011tab\012line\134slash ro - ext4 /dev/two ro
13 11 0:4 / /media/originals/m1/nested ro - ext4 /dev/three ro
14 1 0:2 / /media/originals-other/m2 ro - ext4 /dev/one ro
15 10 0:5 / /media/originals/m1 ro - ext4 /dev/four ro";
        assert_eq!(
            mount_names(mounts, Path::new("/media/originals")),
            ["m1", "with space\ttab\nline\\slash"]
        );
    }

    #[test]
    fn classifies_supported_extensions_case_insensitively() {
        assert_eq!(kind("person/album/01.HEIC"), Some("image"));
        assert_eq!(kind("person/album/02.Mp4"), Some("video"));
    }

    #[test]
    fn skips_sidecars_and_names_without_media_extensions() {
        for name in ["01.jpg.xmp", "README", "directory.mp4/README", ".jpg"] {
            assert_eq!(kind(name), None, "{name}");
        }
    }
}

#[cfg(all(test, feature = "postgres-tests"))]
pub(crate) mod integration;
