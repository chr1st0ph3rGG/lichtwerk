mod plugin;

use crate::State;
use anyhow::{Context, Result, ensure};
use plugin::{Tag, TagScripts};
use sqlx::{Connection, PgConnection, Row};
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
        .context("Reading the Media source marker timed out")?
}

async fn check_marker(state: &State) -> Result<()> {
    let path = state.settings.source.join(".gallery-source-id");
    let metadata = fs::symlink_metadata(&path)
        .await
        .context("Media source marker is unavailable")?;
    ensure!(
        metadata.is_file() && metadata.len() < 1024,
        "Invalid Media source marker"
    );
    let marker = fs::read_to_string(path).await?;
    ensure!(
        marker.trim() == state.settings.source_id.trim(),
        "Media source marker does not match"
    );
    Ok(())
}

pub async fn is_configured<'e>(state: &State, db: impl sqlx::PgExecutor<'e>) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM source_identity WHERE identifier=$1)")
        .bind(&state.settings.source_id)
        .fetch_one(db)
        .await
}

pub async fn complete_setup(state: &State) -> sqlx::Result<bool> {
    let mut tx = state.db.begin().await?;
    let inserted = sqlx::query(
        "INSERT INTO source_identity(identifier) VALUES ($1) ON CONFLICT(singleton) DO NOTHING",
    )
    .bind(&state.settings.source_id)
    .execute(&mut *tx)
    .await?;

    if inserted.rows_affected() == 0 {
        return is_configured(state, &mut *tx).await;
    }

    // Publish the source binding and first job together, even in manual scan mode.
    queue(&mut *tx).await?;
    tx.commit().await?;
    Ok(true)
}

pub async fn queue<'e>(db: impl sqlx::PgExecutor<'e>) -> sqlx::Result<i64> {
    sqlx::query_scalar(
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

async fn tick(state: &State) -> Result<()> {
    if !is_configured(state, &state.db).await? {
        return Ok(());
    }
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
            active = Some(queue(&mut connection).await?);
        }
    }
    if let Some(id) = active
        && let Err(error) = scan(state, &mut connection, id).await
    {
        if error.downcast_ref::<sqlx::Error>().is_some() {
            return Err(error);
        }
        tracing::warn!(id, %error, "Media scan failed");
        sqlx::query(
            "WITH discarded AS (DELETE FROM scan_dirs WHERE scan_id=$1),
                  discarded_covers AS (DELETE FROM scan_lua_covers WHERE scan_id=$1)
             UPDATE scans SET state='failed', error=$2, finished_at=now() WHERE id=$1",
        )
        .bind(id)
        .bind(format!("{error:#}"))
        .execute(&mut connection)
        .await?;
    }
    Ok(())
}

async fn scan(state: &State, connection: &mut PgConnection, id: i64) -> Result<()> {
    check_source(state).await?;
    // The initial directory and running state are committed together.
    sqlx::query(
        "WITH started AS (UPDATE scans SET state='running' WHERE id=$1 AND state='queued' RETURNING id)
         INSERT INTO scan_dirs (scan_id,path) SELECT id,'' FROM started",
    ).bind(id).execute(&mut *connection).await?;

    let scripts = TagScripts::load(
        state.settings.scan_plugins_config.as_deref(),
        state.settings.tag_script.as_deref(),
        &state.settings.source,
    )
    .await?;
    let pinned = sqlx::query(
        "UPDATE scans SET lua_revision=COALESCE(lua_revision,$2)
         WHERE id=$1 AND (lua_revision IS NULL OR lua_revision=$2)",
    )
    .bind(id)
    .bind(&scripts.revision)
    .execute(&mut *connection)
    .await?;
    ensure!(
        pinned.rows_affected() == 1,
        "Scan plugins changed during an interrupted scan. Start a new scan."
    );
    let script = scripts.active().then_some(&scripts);
    while let Some(path) = sqlx::query_scalar::<_, String>(
        "SELECT path FROM scan_dirs WHERE scan_id=$1 ORDER BY path LIMIT 1",
    )
    .bind(id)
    .fetch_optional(&mut *connection)
    .await?
    {
        check_source(state).await?;
        visit(state, connection, id, &path, script)
            .await
            .with_context(|| format!("Could not finish scanning directory {path}"))?;
    }
    check_source(state).await?;
    let mut tx = connection.begin().await?;
    if let Some(script) = script {
        publish_lua_covers(&mut tx, id, script).await?;
        check_source(state).await?;
    }
    sqlx::query(
        "WITH missing AS (UPDATE media SET available=false WHERE available AND last_scan<>$1),
              clear_covers AS (DELETE FROM scan_lua_covers WHERE scan_id=$1)
         UPDATE scans SET state='done', finished_at=now() WHERE id=$1",
    )
    .bind(id)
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
        let covers: Vec<(i64, String, Option<i64>)> = sqlx::query_as(
            "SELECT c.tag_id,c.path,m.id FROM scan_lua_covers c
             LEFT JOIN media m ON m.path=c.path AND m.last_scan=$1 AND m.available AND m.kind='image'
             WHERE c.scan_id=$1 AND c.tag_id>$2 ORDER BY c.tag_id LIMIT 128",
        )
        .bind(scan)
        .bind(after)
        .fetch_all(&mut *connection)
        .await?;
        if covers.is_empty() {
            break;
        }
        for (tag, path, media) in covers {
            let image = if media.is_none() {
                let context = format!("Could not read Lua cover {path}");
                Some(script.cover_image(path).await.with_context(|| context)?)
            } else {
                None
            };
            sqlx::query(
                "INSERT INTO tag_covers(tag_id,lua_media_id,lua_image) VALUES($1,$2,$3)
                 ON CONFLICT(tag_id) DO UPDATE SET lua_media_id=excluded.lua_media_id,lua_image=excluded.lua_image",
            )
            .bind(tag)
            .bind(media)
            .bind(image)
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
    script: Option<&TagScripts>,
) -> Result<()> {
    let (person_id, album_id) = classify(connection, path).await?;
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
        if !entry_type.is_dir() && (!entry_type.is_file() || person_id.is_none()) {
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
            let relative = format!("{path}/{name}");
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
                // Root-level files are skipped above when `person_id` is `None`,
                // so `path` is always non-empty here.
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
    let person = names.next().context("Person directory is missing")?;
    let person_id = sqlx::query_scalar(
        "INSERT INTO tags(namespace,name,tag_key) VALUES('person',$1,$2) ON CONFLICT(namespace,tag_key) DO UPDATE SET tag_key=excluded.tag_key RETURNING id",
    ).bind(person).bind(format!("name:{}",person.to_lowercase())).fetch_one(&mut *connection).await?;
    let Some(album) = names.next() else {
        return Ok((Some(person_id), None));
    };
    let album_id = sqlx::query_scalar(
        "INSERT INTO tags(namespace,tag_key,source_path,name,source_person_id) VALUES('album','path:'||$1,$1,$2,$3)
         ON CONFLICT(namespace,tag_key) DO UPDATE SET tag_key=excluded.tag_key RETURNING id",
    )
    .bind(format!("{person}/{album}"))
    .bind(album)
    .bind(person_id)
    .fetch_one(&mut *connection)
    .await?;
    sqlx::query("INSERT INTO tag_links(owner_tag_id,tag_id,imported) VALUES($1,$2,true) ON CONFLICT DO NOTHING")
        .bind(album_id).bind(person_id).execute(connection).await?;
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
        sqlx::query("INSERT INTO scan_dirs SELECT $1,unnest($2::text[]) ON CONFLICT DO NOTHING")
            .bind(scan)
            .bind(directories)
            .execute(&mut *connection)
            .await?;
    }
    let Some(person) = person.filter(|_| !files.is_empty()) else {
        return Ok(());
    };
    let paths: Vec<_> = files.iter().map(|file| file.path.as_str()).collect();
    let names: Vec<_> = files.iter().map(|file| file.name.as_str()).collect();
    let kinds: Vec<_> = files.iter().map(|file| file.kind).collect();
    let sizes: Vec<_> = files.iter().map(|file| file.bytes).collect();
    let keys: Vec<_> = files
        .iter()
        .map(|file| crate::filename::sort_key(&file.name))
        .collect();
    let times: Vec<_> = files.iter().map(|file| file.modified).collect();
    sqlx::query(
        "WITH imported AS (
           INSERT INTO media(path,name,kind,size,modified_ns,filename_order,person_id,album_id,last_scan)
           SELECT path,name,kind,size,mtime,filename_order,$7,$8,$9
           FROM unnest($1::text[],$2::text[],$3::text[],$4::bigint[],$5::bigint[],$6::bytea[]) AS source(path,name,kind,size,mtime,filename_order)
           ON CONFLICT(path) DO UPDATE SET
             version=media.version+CASE WHEN (media.size,media.modified_ns)<>(excluded.size,excluded.modified_ns) THEN 1 ELSE 0 END,
             size=excluded.size, modified_ns=excluded.modified_ns, last_scan=excluded.last_scan, available=true
           RETURNING id,version
         ), memberships AS (
           INSERT INTO media_tags(media_id,tag_id,imported)
           SELECT id,t.tag,true FROM imported CROSS JOIN (VALUES ($7::bigint),($8::bigint)) t(tag)
           WHERE t.tag IS NOT NULL ON CONFLICT DO NOTHING
         ), obsolete AS (
           DELETE FROM previews p USING imported i WHERE p.media_id=i.id AND p.version<>i.version
         )
         INSERT INTO previews (media_id,version,variant)
         SELECT id,version,'grid' FROM imported i
         WHERE NOT EXISTS (SELECT 1 FROM media m WHERE m.id=i.id AND m.version=i.version)
         ON CONFLICT DO NOTHING",
    ).bind(paths).bind(names).bind(kinds).bind(sizes).bind(times).bind(keys)
        .bind(person).bind(album).bind(scan).execute(&mut *connection).await?;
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

    let paths: Vec<_> = files.iter().map(|file| file.path.as_str()).collect();
    let assignments: Vec<_> = files
        .iter()
        .flat_map(|file| {
            file.lua_tags.iter().flatten().map(|tag| Assignment {
                path: &file.path,
                tag,
            })
        })
        .collect();
    sqlx::query(
        "WITH input AS (
           SELECT * FROM jsonb_to_recordset($2::jsonb) AS a(path text,namespace text,name text,key text,image text,plugin_priority integer)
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
         ), stale AS (
           DELETE FROM media_tags mt USING media m
           WHERE mt.media_id=m.id AND m.path=ANY($1) AND mt.lua_managed
           AND NOT EXISTS (SELECT 1 FROM desired d WHERE (d.media_id,d.tag_id)=(mt.media_id,mt.tag_id))
         )
         INSERT INTO media_tags(media_id,tag_id,imported,lua_managed)
         SELECT media_id,tag_id,true,true FROM desired ON CONFLICT DO NOTHING",
    )
    .bind(paths)
    .bind(sqlx::types::Json(assignments))
    .bind(scan)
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
    status["setup_complete"] = is_configured(state, &state.db).await?.into();
    status["source_online"] = check_source(state).await.is_ok().into();
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::kind;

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
