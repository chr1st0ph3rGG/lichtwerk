use crate::State;
use anyhow::{Context, Result, ensure};
use sqlx::{PgConnection, Row};
use std::{
    path::{Component, Path},
    time::{Duration, UNIX_EPOCH},
};
use tokio::{
    fs,
    time::{sleep, timeout},
};

const SCAN_LOCK: i64 = 709_470_041;
const BATCH: usize = 256;

pub async fn check_source(state: &State) -> Result<()> {
    timeout(Duration::from_secs(5), check_marker(state))
        .await
        .context("Reading the NAS source marker timed out")?
}

async fn check_marker(state: &State) -> Result<()> {
    let path = state.settings.source.join(".gallery-source-id");
    let metadata = fs::symlink_metadata(&path)
        .await
        .context("NAS source marker is unavailable")?;
    ensure!(
        metadata.is_file() && metadata.len() < 1024,
        "Invalid NAS source marker"
    );
    let marker = fs::read_to_string(path).await?;
    ensure!(
        marker.trim() == state.settings.source_id.trim(),
        "NAS source marker does not match"
    );
    Ok(())
}

pub async fn queue(state: &State) -> Result<i64> {
    let id = sqlx::query_scalar(
        "INSERT INTO scans DEFAULT VALUES
         ON CONFLICT ((1)) WHERE state IN ('queued','running')
         DO UPDATE SET state = scans.state RETURNING id",
    )
    .fetch_one(&state.db)
    .await?;
    Ok(id)
}

pub async fn run(state: State) -> Result<()> {
    loop {
        if let Err(error) = tick(&state).await {
            tracing::error!(%error, "Indexer");
        }
        sleep(Duration::from_secs(2)).await;
    }
}

async fn tick(state: &State) -> Result<()> {
    let mut connection = state.db.acquire().await?.detach();
    let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(SCAN_LOCK)
        .fetch_one(&mut connection)
        .await?;
    if !locked {
        return Ok(());
    }
    let mut active: Option<i64> =
        sqlx::query_scalar("SELECT id FROM scans WHERE state IN ('queued','running')")
            .fetch_optional(&mut connection)
            .await?;
    if active.is_none() && !state.settings.scan_interval.is_zero() {
        let age: Option<f64> = sqlx::query_scalar(
            "SELECT EXTRACT(epoch FROM now() - max(finished_at))::double precision FROM scans",
        )
        .fetch_one(&mut connection)
        .await?;
        if age.is_none_or(|value| value >= state.settings.scan_interval.as_secs_f64()) {
            active = Some(queue(state).await?);
        }
    }
    if let Some(id) = active {
        if let Err(error) = scan(state, &mut connection, id).await {
            if error.downcast_ref::<sqlx::Error>().is_some() {
                return Err(error);
            }
            tracing::warn!(id, %error, "NAS scan failed");
            sqlx::query(
                "WITH discarded AS (DELETE FROM scan_dirs WHERE scan_id=$1)
                 UPDATE scans SET state='failed', error=$2, finished_at=now() WHERE id=$1",
            )
            .bind(id)
            .bind(format!("{error:#}"))
            .execute(&mut connection)
            .await?;
        }
    }
    Ok(())
}

async fn scan(state: &State, connection: &mut PgConnection, id: i64) -> Result<()> {
    check_source(state).await?;
    let identifier: String = sqlx::query_scalar(
        "INSERT INTO source_identity(identifier) VALUES ($1) ON CONFLICT(singleton)
         DO UPDATE SET identifier=source_identity.identifier RETURNING identifier",
    )
    .bind(&state.settings.source_id)
    .fetch_one(&mut *connection)
    .await?;
    ensure!(
        identifier == state.settings.source_id,
        "The catalog belongs to another media source"
    );
    // The initial directory and running state are committed together.
    sqlx::query(
        "WITH started AS (UPDATE scans SET state='running' WHERE id=$1 AND state='queued' RETURNING id)
         INSERT INTO scan_dirs (scan_id,path) SELECT id,'' FROM started",
    ).bind(id).execute(&mut *connection).await?;

    while let Some(path) = sqlx::query_scalar::<_, String>(
        "SELECT path FROM scan_dirs WHERE scan_id=$1 ORDER BY path LIMIT 1",
    )
    .bind(id)
    .fetch_optional(&mut *connection)
    .await?
    {
        check_source(state).await?;
        visit(state, connection, id, &path)
            .await
            .with_context(|| format!("Could not finish scanning directory {path}"))?;
    }
    check_source(state).await?;
    sqlx::query(
        "WITH missing AS (UPDATE media SET available=false WHERE available AND last_scan<>$1)
         UPDATE scans SET state='done', finished_at=now() WHERE id=$1",
    )
    .bind(id)
    .execute(connection)
    .await?;
    Ok(())
}

struct FileEntry {
    path: String,
    name: String,
    kind: &'static str,
    bytes: i64,
    modified: i64,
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

async fn visit(state: &State, connection: &mut PgConnection, id: i64, path: &str) -> Result<()> {
    let (model_id, album_id) = classify(connection, path).await?;
    let directory = if path.is_empty() {
        state.settings.source.clone()
    } else {
        safe_path(state, path).await?
    };
    let mut entries = fs::read_dir(directory).await?;
    let mut files = Vec::with_capacity(BATCH);
    let mut directories = Vec::with_capacity(BATCH);
    let mut count = 0i64;

    while let Some(entry) = entries.next_entry().await? {
        let entry_type = entry.file_type().await?;
        if !entry_type.is_dir() && (!entry_type.is_file() || model_id.is_none()) {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else {
            tracing::warn!(
                directory = path,
                "Skipped a NAS entry with a non-UTF-8 name"
            );
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let relative = if path.is_empty() {
            name.clone()
        } else {
            format!("{path}/{name}")
        };
        if entry_type.is_dir() {
            directories.push(relative);
        } else if let Some(kind) = kind(&name) {
            let metadata = entry.metadata().await?;
            let time = metadata.modified()?;
            let nanos = match time.duration_since(UNIX_EPOCH) {
                Ok(value) => value.as_nanos() as i128,
                Err(error) => -(error.duration().as_nanos() as i128),
            };
            files.push(FileEntry {
                path: relative,
                name,
                kind,
                bytes: i64::try_from(metadata.len())?,
                modified: i64::try_from(nanos)?,
            });
            count += 1;
        }
        if files.len() == BATCH || directories.len() == BATCH {
            flush(connection, id, model_id, album_id, &files, &directories).await?;
            files.clear();
            directories.clear();
        }
    }
    flush(connection, id, model_id, album_id, &files, &directories).await?;
    sqlx::query(
        "WITH removed AS (DELETE FROM scan_dirs WHERE scan_id=$1 AND path=$2 RETURNING scan_id)
         UPDATE scans SET files=files+$3,directories=directories+1 WHERE id IN (SELECT scan_id FROM removed)",
    ).bind(id).bind(path).bind(count).execute(connection).await?;
    Ok(())
}

async fn classify(connection: &mut PgConnection, path: &str) -> Result<(Option<i64>, Option<i64>)> {
    if path.is_empty() {
        return Ok((None, None));
    }
    let mut names = path.split('/');
    let model = names.next().context("Model directory is missing")?;
    let model_id = sqlx::query_scalar(
        "INSERT INTO models(name) VALUES($1) ON CONFLICT(name) DO UPDATE SET name=excluded.name RETURNING id",
    ).bind(model).fetch_one(&mut *connection).await?;
    let Some(album) = names.next() else {
        return Ok((Some(model_id), None));
    };
    let album_id = sqlx::query_scalar(
        "INSERT INTO albums(path,name,model_id) VALUES($1,$2,$3)
         ON CONFLICT(path) DO UPDATE SET name=excluded.name RETURNING id",
    )
    .bind(format!("{model}/{album}"))
    .bind(album)
    .bind(model_id)
    .fetch_one(connection)
    .await?;
    Ok((Some(model_id), Some(album_id)))
}

async fn flush(
    connection: &mut PgConnection,
    scan: i64,
    model: Option<i64>,
    album: Option<i64>,
    files: &[FileEntry],
    directories: &[String],
) -> Result<()> {
    if !directories.is_empty() {
        sqlx::query("INSERT INTO scan_dirs SELECT $1,unnest($2::text[]) ON CONFLICT DO NOTHING")
            .bind(scan)
            .bind(directories)
            .execute(&mut *connection)
            .await?;
    }
    let Some(model) = model.filter(|_| !files.is_empty()) else {
        return Ok(());
    };
    let paths: Vec<_> = files.iter().map(|file| file.path.as_str()).collect();
    let names: Vec<_> = files.iter().map(|file| file.name.as_str()).collect();
    let kinds: Vec<_> = files.iter().map(|file| file.kind).collect();
    let sizes: Vec<_> = files.iter().map(|file| file.bytes).collect();
    let times: Vec<_> = files.iter().map(|file| file.modified).collect();
    sqlx::query(
        "WITH imported AS (
           INSERT INTO media(path,name,kind,size,modified_ns,model_id,album_id,last_scan)
           SELECT path,name,kind,size,mtime,$6,$7,$8
           FROM unnest($1::text[],$2::text[],$3::text[],$4::bigint[],$5::bigint[]) AS source(path,name,kind,size,mtime)
           ON CONFLICT(path) DO UPDATE SET
             version=media.version+CASE WHEN (media.size,media.modified_ns)<>(excluded.size,excluded.modified_ns) THEN 1 ELSE 0 END,
             size=excluded.size, modified_ns=excluded.modified_ns, last_scan=excluded.last_scan, available=true
           RETURNING id,version
         ), obsolete AS (
           DELETE FROM previews p USING imported i WHERE p.media_id=i.id AND p.version<>i.version
         )
         INSERT INTO previews (media_id,version,variant)
         SELECT id,version,'grid' FROM imported i
         WHERE NOT EXISTS (SELECT 1 FROM media m WHERE m.id=i.id AND m.version=i.version)
         ON CONFLICT DO NOTHING",
    ).bind(paths).bind(names).bind(kinds).bind(sizes).bind(times)
        .bind(model).bind(album).bind(scan).execute(connection).await?;
    Ok(())
}

pub async fn safe_path(state: &State, relative: &str) -> Result<std::path::PathBuf> {
    let mut path = state.settings.source.clone();
    for component in Path::new(relative).components() {
        let Component::Normal(name) = component else {
            anyhow::bail!("Invalid relative NAS path")
        };
        path.push(name);
        ensure!(
            !fs::symlink_metadata(&path).await?.is_symlink(),
            "Symbolic link in NAS path"
        );
    }
    Ok(path)
}

pub async fn status(state: &State) -> Result<serde_json::Value> {
    let row =
        sqlx::query("SELECT id,state,files,directories,error FROM scans ORDER BY id DESC LIMIT 1")
            .fetch_optional(&state.db)
            .await?;
    let mut status = row.map_or_else(
        || serde_json::json!({"state":"idle"}),
        |row| {
            serde_json::json!({
                "id":row.get::<i64,_>("id"), "state":row.get::<String,_>("state"),
                "files":row.get::<i64,_>("files"), "directories":row.get::<i64,_>("directories"),
                "error":row.get::<Option<String>,_>("error")
            })
        },
    );
    status["source_online"] = check_source(state).await.is_ok().into();
    Ok(status)
}
