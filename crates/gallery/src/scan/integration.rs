use super::{
    DirectoryClassification, FileEntry, Folder, SCAN_LOCK, apply_lua_tags, checked_entry,
    next_directory_entry, plugin::Tag, prepare_rebuild, queue, read_directory, run_scan_if_active,
    tick,
};
use crate::{Settings, State, auth, catalog, http, tag_media};
use anyhow::Result;
use axum::{
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::Request,
    response::Response,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    fs,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};
use tower::ServiceExt;

pub(crate) struct Gallery {
    pub(crate) root: PathBuf,
    pub(crate) state: State,
    pub(crate) cookie: String,
}

impl Drop for Gallery {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Gallery {
    pub(crate) async fn new(db: PgPool) -> Result<Self> {
        let gallery = Self::unconfigured(db).await?;
        gallery.first_scan().await?;
        Ok(gallery)
    }

    async fn first_scan(&self) -> Result<()> {
        assert_eq!(self.post("/api/setup", json!({})).await?.status(), 200);
        tick(&self.state).await
    }

    pub(crate) async fn unconfigured(db: PgPool) -> Result<Self> {
        let root = std::env::temp_dir().join(format!("lichtwerk-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root)?;
        let password = uuid::Uuid::new_v4().to_string();
        let state = State {
            db,
            mounts: Default::default(),
            login: Default::default(),
            settings: Arc::new(Settings {
                source: root.join("source"),
                mountinfo: None,
                cache: root.join("cache"),
                cache_bytes: 1024 * 1024,
                web: root.join("web"),
                password: Some(auth::hash_password(&password)?),
                secure_cookie: true,
                scan_interval: Duration::ZERO,
                tag_script: None,
                scan_plugins_config: None,
                scan_plugins_only: false,
                scan_excludes: crate::scan::default_excludes(),
                trusted_proxies: Vec::new(),
                preview_overrides: Default::default(),
                workers: 1,
            }),
        };
        let mut gallery = Self {
            root,
            state,
            cookie: String::new(),
        };
        let source = &gallery.state.settings.source;
        fs::create_dir_all(source.join("Ada/Trip"))?;
        fs::create_dir_all(source.join("Sam/Trip"))?;
        for file in [
            "Ada/Trip/10.jpg",
            "Ada/Trip/2.jpg",
            "Ada/clip.mp4",
            "Sam/Trip/50%_off.jpg",
            "ignored.txt",
            "Ada/notes.txt",
        ] {
            fs::write(source.join(file), b"0123456789")?;
        }
        let login = gallery
            .post("/api/login", json!({"password":password}))
            .await?;
        assert_eq!(login.status(), 200);
        gallery.cookie = login.headers()["set-cookie"]
            .to_str()?
            .split(';')
            .next()
            .unwrap_or_default()
            .into();
        Ok(gallery)
    }

    pub(crate) async fn rescan(&self) -> Result<()> {
        queue(&self.state.db).await?;
        tick(&self.state).await
    }

    pub(crate) async fn request(&self, mut request: Request<Body>) -> Result<Response> {
        if request
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .is_none()
        {
            request.extensions_mut().insert(ConnectInfo(SocketAddr::new(
                IpAddr::V4(Ipv4Addr::LOCALHOST),
                40000,
            )));
        }
        Ok(http::router(self.state.clone()).oneshot(request).await?)
    }

    pub(crate) async fn post(&self, path: &str, data: Value) -> Result<Response> {
        self.post_from(IpAddr::V4(Ipv4Addr::LOCALHOST), path, data)
            .await
    }

    pub(crate) async fn post_from(
        &self,
        client: IpAddr,
        path: &str,
        data: Value,
    ) -> Result<Response> {
        let mut request = Request::post(path)
            .header("cookie", &self.cookie)
            .header("x-gallery-request", "1")
            .header("content-type", "application/json")
            .body(Body::from(data.to_string()))?;
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::new(client, 40000)));
        self.request(request).await
    }

    pub(crate) async fn get(&self, path: &str) -> Result<Value> {
        let response = self
            .request(
                Request::get(path)
                    .header("cookie", &self.cookie)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), 200, "{path}");
        decode(response).await
    }

    pub(crate) async fn id(&self, name: &str) -> Result<i64> {
        Ok(sqlx::query_scalar("SELECT id FROM media WHERE name=$1")
            .bind(name)
            .fetch_one(&self.state.db)
            .await?)
    }

    pub(crate) async fn album(&self) -> Result<i64> {
        Ok(
            sqlx::query_scalar("SELECT id FROM tags WHERE source_path='Ada/Trip'")
                .fetch_one(&self.state.db)
                .await?,
        )
    }
}

pub(crate) async fn decode(response: Response) -> Result<Value> {
    Ok(serde_json::from_slice(
        &to_bytes(response.into_body(), 1024 * 1024).await?,
    )?)
}

#[sqlx::test]
async fn imports_person_media_and_skips_sidecars(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let page = g.get("/api/media").await?;
    assert_eq!(page["items"].as_array().expect("items").len(), 4);
    let videos = g.get("/api/media?kind=video").await?;
    assert_eq!(videos["items"][0]["name"], "clip.mp4");
    assert!(videos["items"][0]["album_id"].is_null());
    Ok(())
}

#[sqlx::test]
async fn failed_scan_retains_catalog_until_source_recovers(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let source = &g.state.settings.source;
    fs::remove_file(source.join("Ada/clip.mp4"))?;
    let offline = g.root.join("offline");
    fs::rename(source, &offline)?;
    fs::create_dir(source)?;
    g.rescan().await?;
    assert_eq!(
        g.get("/api/media?kind=video").await?["items"][0]["name"],
        "clip.mp4"
    );
    assert_eq!(g.get("/api/status").await?["source_online"], false);
    fs::remove_dir(source)?;
    fs::rename(offline, source)?;
    g.rescan().await?;
    assert_eq!(g.get("/api/media?kind=video").await?["items"], json!([]));
    Ok(())
}

#[sqlx::test]
async fn excluded_folders_and_empty_directories_do_not_create_tags(db: PgPool) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .scan_excludes
        .push("Custom".into());
    let source = &g.state.settings.source;
    fs::create_dir_all(source.join("Empty/Nested"))?;
    fs::create_dir_all(source.join("OnlyNotes"))?;
    fs::write(source.join("OnlyNotes/readme.txt"), b"note")?;
    fs::create_dir_all(source.join("lost+found"))?;
    fs::write(source.join("lost+found/recovered.jpg"), b"recovered")?;
    fs::create_dir_all(source.join("@eaDir/Ada"))?;
    fs::write(source.join("@eaDir/Ada/thumb.jpg"), b"thumb")?;
    fs::create_dir_all(source.join("Ada/@eaDir"))?;
    fs::write(source.join("Ada/@eaDir/nested.jpg"), b"nested thumb")?;
    fs::create_dir_all(source.join("Custom"))?;
    fs::write(source.join("Custom/private.jpg"), b"private")?;
    fs::create_dir_all(source.join(".hidden"))?;
    fs::write(source.join(".hidden/hidden.jpg"), b"hidden")?;
    assert_eq!(g.post("/api/setup", json!({})).await?.status(), 200);
    tick(&g.state).await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");

    let paths: Vec<String> = sqlx::query_scalar("SELECT path FROM media ORDER BY path")
        .fetch_all(&g.state.db)
        .await?;
    assert_eq!(
        paths,
        [
            "Ada/Trip/10.jpg",
            "Ada/Trip/2.jpg",
            "Ada/clip.mp4",
            "Sam/Trip/50%_off.jpg"
        ]
    );
    let people: Vec<String> =
        sqlx::query_scalar("SELECT name FROM tags WHERE namespace='person' ORDER BY name")
            .fetch_all(&g.state.db)
            .await?;
    assert_eq!(people, ["Ada", "Sam"]);
    let albums: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT name FROM tags WHERE namespace='album' ORDER BY name")
            .fetch_all(&g.state.db)
            .await?;
    assert_eq!(albums, ["Trip"]);
    Ok(())
}

#[cfg(unix)]
#[sqlx::test]
async fn unreadable_directory_is_skipped_and_only_its_subtree_stays_unchanged(
    db: PgPool,
) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let g = Gallery::new(db).await?;
    let source = g.state.settings.source.clone();
    fs::create_dir_all(source.join("Secret/Deep"))?;
    fs::write(source.join("Secret/Deep/inside.jpg"), b"secret")?;
    fs::create_dir_all(source.join("Zoe/Trip"))?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    let secret = source.join("Secret");
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o000))?;

    fs::write(source.join("Zoe/Trip/after.jpg"), b"later")?;
    fs::remove_file(source.join("Ada/clip.mp4"))?;
    let result = g.rescan().await;
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o755))?;
    result?;

    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "done", "{status}");
    let skipped = status["skipped"].as_array().expect("skipped entries");
    assert_eq!(skipped.len(), 1, "{status}");
    assert_eq!(skipped[0]["path"], "Secret");
    assert!(skipped[0]["error"].is_string());

    let available: bool =
        sqlx::query_scalar("SELECT available FROM media WHERE path='Secret/Deep/inside.jpg'")
            .fetch_one(&g.state.db)
            .await?;
    assert!(available);
    assert_eq!(g.get("/api/media?kind=video").await?["items"], json!([]));
    let imported: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM media WHERE path='Zoe/Trip/after.jpg' AND available",
    )
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(imported, 1);
    Ok(())
}

#[sqlx::test]
async fn manual_rebuild_requires_confirmation_and_replaces_the_catalog(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let old_id = g.id("2.jpg").await?;
    let old_album = g.album().await?;
    let tag = catalog::create_tag(&g.state, "", "Manual").await?.id;
    catalog::bulk_label(&g.state, &[old_id], vec![tag], None, false).await?;
    let source = g.state.settings.source.join("Ada/Trip/2.jpg");
    let original = fs::read(&source)?;
    let endpoint = "/api/scan/rebuild";
    let confirm = json!({"confirmed":true,"confirmation":"REBUILD"});
    for body in [
        json!({"confirmed":false,"confirmation":"REBUILD"}),
        json!({"confirmed":true,"confirmation":"rebuild"}),
    ] {
        assert_eq!(g.post(endpoint, body).await?.status(), 400);
    }
    assert_eq!(g.get("/api/status").await?["state"], "done");
    queue(&g.state.db).await?;
    assert_eq!(g.post(endpoint, confirm.clone()).await?.status(), 409);
    tick(&g.state).await?;
    assert_eq!(g.id("2.jpg").await?, old_id);

    install_tag_script(
        &mut g,
        "return {api_version=1,tags_for_media=function() return {'topic::Fresh import'} end}",
    )?;
    assert_eq!(g.post(endpoint, confirm.clone()).await?.status(), 200);
    assert_eq!(g.post(endpoint, confirm).await?.status(), 409);
    assert_eq!(g.get("/api/status").await?["rebuild"], true);
    assert_eq!(g.id("2.jpg").await?, old_id);
    tick(&g.state).await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "done", "{status}");
    assert_eq!(status["rebuild"], true);
    assert_ne!(g.id("2.jpg").await?, old_id);
    assert_ne!(g.album().await?, old_album);
    assert_eq!(g.get("/api/options?q=Manual").await?["tags"], json!([]));
    assert_eq!(
        g.get("/api/options?q=Fresh%20import").await?["tags"][0]["name"],
        "Fresh import"
    );
    assert_eq!(fs::read(source)?, original);
    assert_eq!(status["setup_complete"], true);
    Ok(())
}

#[sqlx::test]
async fn rebuild_restores_catalog_views_and_foreign_keys(db: PgPool) -> Result<()> {
    let g = Gallery::unconfigured(db).await?;
    fs::write(g.state.settings.source.join("plain.jpg"), b"plain")?;
    g.first_scan().await?;
    let request = json!({"confirmed":true,"confirmation":"REBUILD"});
    assert_eq!(g.post("/api/scan/rebuild", request).await?.status(), 200);
    tick(&g.state).await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");

    let media = g.id("plain.jpg").await?;
    let album = catalog::create_tag(&g.state, "album", "Rebuilt album")
        .await?
        .id;
    let site = catalog::create_tag(&g.state, "site", "Rebuilt site")
        .await?
        .id;
    let response = g
        .post(
            "/api/media/labels",
            json!({"media_ids":[media],"tag_ids":[site]}),
        )
        .await?;
    let status = response.status();
    let body = decode(response).await?;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        g.post(&format!("/api/album/{album}/label"), json!({"tag_id":site}))
            .await?
            .status(),
        200
    );
    let media_views: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM media_tag_assignments
         WHERE tag_id=$1 AND tag_namespace='site' AND media_id=$2",
    )
    .bind(site)
    .bind(media)
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(media_views, 1);
    let album_views: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM tag_assignments WHERE tag_id=$1 AND owner_tag_id=$2",
    )
    .bind(site)
    .bind(album)
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(album_views, 1);

    // The rebuilt tables keep their foreign keys: invalid assignments fail.
    let result = sqlx::query(
        "INSERT INTO media_tags(media_id,tag_id,tag_namespace) VALUES($1,2147483647,'topic')",
    )
    .bind(media)
    .execute(&g.state.db)
    .await;
    assert!(
        matches!(result, Err(sqlx::Error::Database(ref error)) if error.is_foreign_key_violation()),
        "{result:?}"
    );
    let result = sqlx::query("UPDATE media SET site_id=2147483647 WHERE id=$1")
        .bind(media)
        .execute(&g.state.db)
        .await;
    assert!(
        matches!(result, Err(sqlx::Error::Database(ref error)) if error.is_foreign_key_violation()),
        "{result:?}"
    );
    Ok(())
}

#[sqlx::test]
async fn failed_rebuild_preserves_the_previous_catalog(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let id = g.id("2.jpg").await?;
    let tag = catalog::create_tag(&g.state, "", "Manual").await?.id;
    catalog::bulk_label(&g.state, &[id], vec![tag], None, false).await?;
    install_tag_script(
        &mut g,
        "return {api_version=1,tags_for_media=function(media) if media.name == '50%_off.jpg' then error('rebuild failure') end return {'topic::Fresh import'} end}",
    )?;
    let request = json!({"confirmed":true,"confirmation":"REBUILD"});
    assert_eq!(g.post("/api/scan/rebuild", request).await?.status(), 200);
    tick(&g.state).await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "failed", "{status}");
    assert!(
        status["error"]
            .as_str()
            .is_some_and(|error| error.contains("rebuild failure"))
    );
    assert_eq!(g.id("2.jpg").await?, id);
    assert_eq!(
        g.get(&format!("/api/media?tags={tag}")).await?["items"][0]["id"],
        id
    );
    assert_eq!(
        g.get("/api/options?q=Fresh%20import").await?["tags"],
        json!([])
    );
    let schemas: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_namespace WHERE nspname ~ '^rebuild_catalog_(old_)?[0-9]+$'",
    )
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(schemas, 0);
    Ok(())
}

#[sqlx::test]
async fn rebuild_does_not_block_preview_requests(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let old_id = g.id("2.jpg").await?;
    for album in 0..300 {
        let directory = g
            .state
            .settings
            .source
            .join("Bulk")
            .join(format!("Album{album:03}"));
        fs::create_dir_all(&directory)?;
        fs::write(directory.join("01.jpg"), b"0123456789")?;
    }
    let queued = super::queue_rebuild(&g.state.db)
        .await?
        .expect("queued rebuild");
    let state = g.state.clone();
    let scan = tokio::spawn(async move { tick(&state).await });
    loop {
        let status: String = sqlx::query_scalar("SELECT state FROM scans WHERE id=$1")
            .bind(queued)
            .fetch_one(&g.state.db)
            .await?;
        if status == "running" {
            break;
        }
        assert!(!scan.is_finished(), "rebuild finished before it started");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        !scan.is_finished(),
        "rebuild fixture finished before the preview request"
    );
    let request = Request::get(format!("/api/preview/{old_id}/1/grid"))
        .header("cookie", &g.cookie)
        .body(Body::empty())?;
    let response = tokio::time::timeout(Duration::from_secs(2), g.request(request))
        .await
        .expect("preview request blocked by the rebuild")?;
    assert_eq!(response.status(), 202);
    scan.await.expect("rebuild task")?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    assert!(g.id("2.jpg").await? > old_id);
    let schemas: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_namespace WHERE nspname ~ '^rebuild_catalog_(old_)?[0-9]+$'",
    )
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(schemas, 0);
    Ok(())
}

#[cfg(unix)]
#[sqlx::test]
async fn rebuild_rolls_back_if_it_cannot_read_the_entire_source(db: PgPool) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let g = Gallery::new(db).await?;
    let id = g.id("2.jpg").await?;
    let directory = g.state.settings.source.join("Ada/Trip");
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o000))?;
    let result = async {
        let payload = json!({"confirmed":true,"confirmation":"REBUILD"});
        assert_eq!(g.post("/api/scan/rebuild", payload).await?.status(), 200);
        tick(&g.state).await
    }
    .await;
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o755))?;
    result?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "failed", "{status}");
    assert!(
        status["error"]
            .as_str()
            .is_some_and(|error| error.contains("Ada/Trip"))
    );
    assert_eq!(g.id("2.jpg").await?, id);
    Ok(())
}

#[sqlx::test]
async fn replaced_file_keeps_tags_but_invalidates_preview(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let id = g.id("2.jpg").await?;
    let tag = catalog::create_tag(&g.state, "", "Keep").await?.id;
    catalog::bulk_label(&g.state, &[id], vec![tag], None, false).await?;
    fs::write(g.state.settings.source.join("Ada/Trip/2.jpg"), b"new")?;
    g.rescan().await?;
    let page = g.get(&format!("/api/media?tags={tag}")).await?;
    assert_eq!(page["items"][0]["id"], id);
    assert_eq!(page["items"][0]["version"], 2);
    let response = g
        .request(
            Request::get(format!("/api/preview/{id}/1/grid"))
                .header("cookie", &g.cookie)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), 404);
    Ok(())
}

#[sqlx::test]
async fn repeated_scan_requests_share_one_job(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let (a, b) = tokio::try_join!(queue(&g.state.db), queue(&g.state.db))?;
    assert_eq!(a, b);
    tick(&g.state).await?;
    assert_ne!(queue(&g.state.db).await?, a);
    Ok(())
}

#[sqlx::test]
async fn paths_cannot_escape_source(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    for path in ["../outside", "/etc/passwd", "Ada/../Sam"] {
        assert!(super::open_original(&g.state, path).await.is_err());
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&g.root, g.state.settings.source.join("link"))?;
        assert!(super::open_original(&g.state, "link/source").await.is_err());
        assert!(super::open_directory(&g.state, "link").await.is_err());
    }
    Ok(())
}

#[sqlx::test]
async fn automatic_cover_is_stable_and_reselects_after_removal(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let album = g.album().await?;
    let first = tag_media::automatic_cover(&g.state, album)
        .await?
        .expect("photo");
    assert_eq!(
        tag_media::automatic_cover(&g.state, album).await?,
        Some(first)
    );
    let path: String = sqlx::query_scalar("SELECT path FROM media WHERE id=$1")
        .bind(first.0)
        .fetch_one(&g.state.db)
        .await?;
    fs::remove_file(g.state.settings.source.join(path))?;
    g.rescan().await?;
    let next = tag_media::automatic_cover(&g.state, album)
        .await?
        .expect("remaining photo");
    assert_ne!(first.0, next.0);
    Ok(())
}

#[sqlx::test]
async fn named_album_covers_take_priority_over_an_existing_automatic_cover(
    db: PgPool,
) -> Result<()> {
    let g = Gallery::new(db).await?;
    let album = g.album().await?;
    let original = tag_media::automatic_cover(&g.state, album)
        .await?
        .expect("photo");
    let source = &g.state.settings.source;
    fs::write(source.join("Ada/Trip/Set-cover-clean.jpg"), b"clean")?;
    fs::write(source.join("Sam/Trip/Other-cover.jpg"), b"other album")?;
    g.rescan().await?;
    let clean = g.id("Set-cover-clean.jpg").await?;
    let selected: Option<i64> =
        sqlx::query_scalar("SELECT automatic_media_id FROM tag_covers WHERE tag_id=$1")
            .bind(album)
            .fetch_one(&g.state.db)
            .await?;
    assert_eq!(selected, Some(clean));
    assert_eq!(
        tag_media::automatic_cover(&g.state, album).await?,
        Some((clean, 1))
    );

    fs::write(source.join("Ada/Trip/Set-COVER.JPG"), b"preferred")?;
    fs::write(source.join("Ada/Trip/Video-cover.mp4"), b"video")?;
    fs::write(source.join("Ada/Trip/Cover-story.jpg"), b"not a suffix")?;
    g.rescan().await?;
    let cover = g.id("Set-COVER.JPG").await?;
    assert_eq!(
        tag_media::automatic_cover(&g.state, album).await?,
        Some((cover, 1))
    );

    fs::remove_file(source.join("Ada/Trip/Set-COVER.JPG"))?;
    g.rescan().await?;
    assert_eq!(
        tag_media::automatic_cover(&g.state, album).await?,
        Some((clean, 1))
    );
    assert_ne!(original.0, clean);
    Ok(())
}

#[sqlx::test]
async fn named_people_and_site_covers_are_promoted_when_assignments_change(
    db: PgPool,
) -> Result<()> {
    let g = Gallery::new(db).await?;
    let source = &g.state.settings.source;
    fs::write(source.join("plain.jpg"), b"plain")?;
    fs::write(source.join("representative-cover.jpg"), b"named")?;
    g.rescan().await?;
    let plain = g.id("plain.jpg").await?;
    let named = g.id("representative-cover.jpg").await?;
    let person = catalog::create_person(&g.state, "Cover person").await?.id;
    let site = catalog::create_tag(&g.state, "site", "Cover site")
        .await?
        .id;
    assert_eq!(
        g.post(
            "/api/media/labels",
            json!({"media_ids":[plain],"tag_ids":[person,site]}),
        )
        .await?
        .status(),
        200
    );
    for tag in [person, site] {
        assert_eq!(
            tag_media::automatic_cover(&g.state, tag).await?,
            Some((plain, 1))
        );
    }
    assert_eq!(
        g.post(
            &format!("/api/asset/{named}/label"),
            json!({"person_id":person}),
        )
        .await?
        .status(),
        200
    );
    assert_eq!(
        g.post(
            "/api/media/labels",
            json!({"media_ids":[named],"tag_ids":[site]}),
        )
        .await?
        .status(),
        200
    );
    for tag in [person, site] {
        let saved: Option<i64> =
            sqlx::query_scalar("SELECT automatic_media_id FROM tag_covers WHERE tag_id=$1")
                .bind(tag)
                .fetch_one(&g.state.db)
                .await?;
        assert_eq!(saved, Some(named));
        assert_eq!(
            tag_media::automatic_cover(&g.state, tag).await?,
            Some((named, 1))
        );
    }
    assert_eq!(
        g.post(
            "/api/media/labels",
            json!({"media_ids":[named],"tag_ids":[site],"remove":true}),
        )
        .await?
        .status(),
        200
    );
    assert_eq!(
        tag_media::automatic_cover(&g.state, site).await?,
        Some((plain, 1))
    );
    assert_eq!(
        tag_media::automatic_cover(&g.state, person).await?,
        Some((named, 1))
    );
    Ok(())
}

#[sqlx::test]
async fn persistent_database_errors_fail_scan_after_retry_limit(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let source = &g.state.settings.source;
    let mut state = 0x1234_5678_9abc_def0u64;
    let mut component = |length: usize| -> String {
        (0..length)
            .map(|_| {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                let alphabet = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
                char::from(alphabet[(state >> 33) as usize % alphabet.len()])
            })
            .collect()
    };
    let mut long = source.join("Ada");
    let mut first_component = String::new();
    for index in 0..13 {
        let name = component(236);
        if index == 0 {
            first_component = name.clone();
        }
        long.push(name);
    }
    fs::create_dir_all(&long)?;
    fs::write(long.join("deep.jpg"), b"deep path")?;
    let queued = queue(&g.state.db).await?;

    let first = tick(&g.state)
        .await
        .expect_err("the first database error is retried");
    let first = format!("{first:#}");
    assert!(
        first.contains("index row size") || first.contains("btree"),
        "{first}"
    );
    let status = g.get("/api/status").await?;
    assert_eq!(status["id"], queued);
    assert_eq!(status["state"], "running");
    assert!(tick(&g.state).await.is_err());
    let failures: i32 = sqlx::query_scalar("SELECT failures FROM scans WHERE id=$1")
        .bind(queued)
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(failures, 2);

    tick(&g.state).await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["id"], queued);
    assert_eq!(status["state"], "failed");
    assert!(
        status["error"]
            .as_str()
            .is_some_and(|error| error.contains("index row size") || error.contains("btree")),
        "{status}"
    );
    let failures: i32 = sqlx::query_scalar("SELECT failures FROM scans WHERE id=$1")
        .bind(queued)
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(failures, 3);
    let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM scan_dirs WHERE scan_id=$1")
        .bind(queued)
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(remaining, 0);

    fs::remove_dir_all(source.join("Ada").join(first_component))?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    Ok(())
}

#[sqlx::test]
async fn scan_status_reports_queued_and_offline_source(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    let body = decode(g.post("/api/scan", json!({})).await?).await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["id"], body["id"]);
    assert_eq!(status["state"], "queued");
    fs::rename(&g.state.settings.source, g.root.join("offline"))?;
    tick(&g.state).await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "failed");
    assert_eq!(status["source_online"], false);
    assert!(
        status["error"]
            .as_str()
            .is_some_and(|error| error.contains("Media directory is unavailable"))
    );
    Ok(())
}

#[sqlx::test]
async fn fresh_catalog_waits_for_confirmed_setup(db: PgPool) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .scan_interval = Duration::from_secs(60);
    tick(&g.state).await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["setup_complete"], false);
    assert_eq!(status["source_online"], true);
    assert_eq!(status["state"], "idle");
    assert_eq!(g.post("/api/scan", json!({})).await?.status(), 409);
    assert_eq!(g.get("/api/media").await?["items"], json!([]));

    let (a, b) = tokio::try_join!(
        g.post("/api/setup", json!({})),
        g.post("/api/setup", json!({})),
    )?;
    assert_eq!(a.status(), 200);
    assert_eq!(b.status(), 200);
    assert_eq!(g.get("/api/status").await?["state"], "queued");
    // A fresh worker state observes the persisted approval and queued job.
    let restarted = g.state.clone();
    tick(&restarted).await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    assert_eq!(g.post("/api/setup", json!({})).await?.status(), 200);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM scans")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(count, 1);
    Ok(())
}

#[sqlx::test]
async fn imports_multiple_mounts_and_rejects_missing_or_replaced_directories(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    let mountinfo = g.root.join("mountinfo");
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .mountinfo = Some(mountinfo.clone());
    let source = &g.state.settings.source;
    fs::create_dir(source.join("m1"))?;
    fs::rename(source.join("Ada"), source.join("m1/Ada"))?;
    fs::create_dir_all(source.join("m2/Ada/Trip"))?;
    fs::write(source.join("m2/Ada/Trip/2.jpg"), b"second library")?;
    fs::write(source.join("m2/Loose.jpg"), b"unassigned")?;
    let mount = |name| {
        format!(
            "1 0 0:1 /{name} {}/{name} ro - ext4 /dev/example ro\n",
            source.display()
        )
    };
    let both = format!("{}{}", mount("m1"), mount("m2"));
    fs::write(&mountinfo, &both)?;
    assert_eq!(g.post("/api/setup", json!({})).await?.status(), 200);
    tick(&g.state).await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");

    let paths: Vec<String> = sqlx::query_scalar("SELECT path FROM media ORDER BY path")
        .fetch_all(&g.state.db)
        .await?;
    assert_eq!(
        paths,
        [
            "m1/Ada/Trip/10.jpg",
            "m1/Ada/Trip/2.jpg",
            "m1/Ada/clip.mp4",
            "m2/Ada/Trip/2.jpg",
            "m2/Loose.jpg"
        ]
    );
    let albums = g.get("/api/albums").await?;
    let mut album_paths: Vec<_> = albums["items"]
        .as_array()
        .expect("albums")
        .iter()
        .filter_map(|album| album["source_path"].as_str())
        .collect();
    album_paths.sort_unstable();
    assert_eq!(album_paths, ["m1/Ada/Trip", "m2/Ada/Trip"]);
    let people: Vec<String> = sqlx::query_scalar("SELECT name FROM tags WHERE namespace='person'")
        .fetch_all(&g.state.db)
        .await?;
    assert_eq!(people, ["Ada"]);

    let id: i64 = sqlx::query_scalar("SELECT id FROM media WHERE path='m2/Ada/Trip/2.jpg'")
        .fetch_one(&g.state.db)
        .await?;
    let original = || -> Result<_> {
        Ok(Request::get(format!("/api/original/{id}"))
            .header("cookie", &g.cookie)
            .body(Body::empty())?)
    };
    let response = g.request(original()?).await?;
    assert_eq!(response.status(), 200);
    assert_eq!(
        to_bytes(response.into_body(), 1024).await?,
        "second library"
    );

    fs::write(&mountinfo, mount("m1"))?;
    g.rescan().await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "failed");
    assert_eq!(status["source_online"], false);
    assert!(
        status["error"]
            .as_str()
            .is_some_and(|error| error.contains("unavailable: m2"))
    );
    assert_eq!(
        g.get("/api/media").await?["items"]
            .as_array()
            .expect("media")
            .len(),
        5
    );

    fs::rename(source.join("m2"), g.root.join("offline"))?;
    fs::create_dir_all(source.join("m2/Ada/Trip"))?;
    fs::write(source.join("m2/Ada/Trip/2.jpg"), b"wrong library")?;
    fs::write(&mountinfo, both)?;
    g.rescan().await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "failed");
    assert_eq!(status["source_online"], false);
    assert!(
        status["error"]
            .as_str()
            .is_some_and(|error| error.contains("changed: m2"))
    );
    assert_eq!(g.request(original()?).await?.status(), 503);
    assert_eq!(
        g.get("/api/media").await?["items"]
            .as_array()
            .expect("media")
            .len(),
        5
    );

    fs::rename(source.join("m2"), g.root.join("replacement"))?;
    fs::rename(g.root.join("offline"), source.join("m2"))?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    assert_eq!(g.request(original()?).await?.status(), 200);
    Ok(())
}

fn install_tag_script(g: &mut Gallery, source: &str) -> Result<()> {
    let path = g.root.join("tags.lua");
    fs::write(&path, source)?;
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .tag_script = Some(path);
    Ok(())
}

#[sqlx::test]
async fn lua_tags_media_in_multiple_namespaces_and_preserves_owned_links(db: PgPool) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    install_tag_script(
        &mut g,
        r#"
return {
    api_version = 1,
    tags_for_media = function(media)
        assert(os == nil and io == nil and package == nil and loadfile == nil)
        if media.kind == "video" then
            return {"format::Video", "Travel"}
        end
        if media.path == "Ada/Trip/" .. media.name then
            return {"person::Sam", "theme::Blue", "Theme::blue", "person::Ada"}
        end
        return {}
    end
}
"#,
    )?;
    g.first_scan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    let tags = g.get("/api/options?q=theme%3A%3Ablue").await?;
    let tags = tags["tags"].as_array().expect("tags");
    assert_eq!(tags.len(), 1);
    let blue = tags[0]["id"].as_i64().expect("tag ID");
    let asset = g.id("2.jpg").await?;
    let second = g.id("10.jpg").await?;
    let video = g.id("clip.mp4").await?;
    let tags = g.get("/api/options?q=Travel").await?;
    let travel = tags["tags"][0]["id"].as_i64().expect("general tag ID");
    assert_eq!(
        g.get(&format!("/api/media?tags={travel}")).await?["items"][0]["id"],
        video
    );
    let sam = catalog::create_person(&g.state, "Sam").await?.id;
    let page = g
        .get(&format!("/api/media?person={sam}&tags={blue}"))
        .await?;
    assert_eq!(page["items"].as_array().expect("items").len(), 2);

    let response = g
        .post(
            &format!("/api/asset/{asset}/label"),
            json!({"tag_id":blue,"remove":true}),
        )
        .await?;
    assert_eq!(response.status(), 200);
    assert_eq!(
        g.post(
            &format!("/api/asset/{asset}/label"),
            json!({"tag":"album::Party"})
        )
        .await?
        .status(),
        200
    );
    assert_eq!(
        catalog::bulk_label(&g.state, &[video], vec![travel], None, false).await?,
        1
    );
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    let page = g.get(&format!("/api/media?tags={blue}")).await?;
    assert_eq!(page["items"].as_array().expect("items").len(), 1);
    assert_eq!(page["items"][0]["id"], second);
    let labels = g.get(&format!("/api/asset/{asset}/label")).await?;
    assert!(
        labels["tags"]
            .as_array()
            .expect("tags")
            .iter()
            .any(|tag| tag["name"] == "Party")
    );
    assert_eq!(
        g.get(&format!("/api/media?tags={travel}")).await?["items"][0]["id"],
        video
    );
    let labels = g.get(&format!("/api/asset/{second}/label")).await?;
    let people: Vec<_> = labels["people"]
        .as_array()
        .expect("people")
        .iter()
        .map(|person| person["name"].as_str().expect("person name"))
        .collect();
    assert!(people.contains(&"Ada"), "{people:?}");
    assert!(people.contains(&"Sam"), "{people:?}");
    assert!(labels["inferred_person"].is_null());
    assert_eq!(
        g.get(&format!("/api/media?album={}", g.album().await?))
            .await?["items"]
            .as_array()
            .expect("album")
            .len(),
        2
    );
    Ok(())
}

#[sqlx::test]
async fn lua_imports_empty_results_with_fallback_and_only_evaluates_new_paths(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let video = g.id("clip.mp4").await?;
    let manual = catalog::create_tag(&g.state, "theme", "Manual").await?.id;
    assert_eq!(
        g.post(
            &format!("/api/asset/{video}/label"),
            json!({"tag_id":manual})
        )
        .await?
        .status(),
        200
    );
    let source = g.state.settings.source.clone();
    fs::create_dir_all(source.join("New/Album"))?;
    fs::write(source.join("New/Album/01.jpg"), b"new photo")?;
    fs::write(source.join("Ada/Trip/first.jpg"), b"first photo")?;
    fs::write(source.join("Ada/Trip/second.jpg"), b"second photo")?;

    for (script, file, tag) in [
        ("first.lua", "first.jpg", "rank::First"),
        ("second.lua", "second.jpg", "rank::Second"),
    ] {
        fs::write(
            g.root.join(script),
            format!(
                "return {{api_version=1,tags_for_media=function(media) if media.name == '{file}' then return {{'{tag}'}} end return {{}} end}}"
            ),
        )?;
    }
    install_plugin_config(&mut g, &["first.lua", "second.lua"])?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");

    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM media")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(count, 7);
    assert_eq!(g.id("clip.mp4").await?, video);
    assert_eq!(
        g.get(&format!("/api/media?tags={manual}")).await?["items"][0]["id"],
        video
    );
    let empty = g.id("01.jpg").await?;
    let labels = g.get(&format!("/api/asset/{empty}/label")).await?;
    assert_eq!(labels["inferred_person"]["name"], "New");
    assert!(
        labels["tags"]
            .as_array()
            .expect("tags")
            .iter()
            .any(|tag| tag["namespace"] == "album" && tag["name"] == "Album")
    );
    assert!(
        !labels["tags"]
            .as_array()
            .expect("tags")
            .iter()
            .any(|tag| tag["name"] == "First" || tag["name"] == "Second")
    );

    fs::write(
        g.root.join("first.lua"),
        "return {api_version=1,tags_for_media=function() return {'rank::Accepted'} end}",
    )?;
    fs::write(
        g.root.join("second.lua"),
        "return {api_version=1,tags_for_media=function() return {} end}",
    )?;
    fs::write(source.join("Ada/Trip/third.jpg"), b"third photo")?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    let accepted = g.get("/api/options?q=rank%3A%3AAccepted").await?["tags"][0]["id"]
        .as_i64()
        .expect("tag ID");
    let accepted_media = g.get(&format!("/api/media?tags={accepted}")).await?;
    assert_eq!(accepted_media["items"].as_array().expect("items").len(), 1);
    assert_eq!(accepted_media["items"][0]["name"], "third.jpg");
    for (tag, file) in [("First", "first.jpg"), ("Second", "second.jpg")] {
        let id = g.get(&format!("/api/options?q=rank%3A%3A{tag}")).await?["tags"][0]["id"]
            .as_i64()
            .expect("tag ID");
        assert_eq!(
            g.get(&format!("/api/media?tags={id}")).await?["items"][0]["name"],
            file
        );
    }
    let empty_labels = g.get(&format!("/api/asset/{empty}/label")).await?;
    assert!(
        !empty_labels["tags"]
            .as_array()
            .expect("tags")
            .iter()
            .any(|tag| tag["name"] == "Accepted")
    );
    Ok(())
}

#[sqlx::test]
async fn failing_lua_scripts_do_not_reconcile_missing_files(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    fs::remove_file(g.state.settings.source.join("Ada/clip.mp4"))?;
    fs::write(g.state.settings.source.join("new.jpg"), b"new photo")?;
    for (script, message) in [
        ("this is not Lua", "Could not load Lua tag script"),
        ("return {api_version=2}", "Unsupported Lua tag API version"),
        ("return {api_version=1}", "must export tags_for_media"),
        (
            "return {api_version=1,tags_for_media=function() return {false} end}",
            "tags must be strings",
        ),
        (
            "return {api_version=1,tags_for_media=function() return {'person::'} end}",
            "invalid tag name",
        ),
        (
            "return {api_version=1,tags_for_media=function() return {named='Tag'} end}",
            "dense array",
        ),
        (
            "return {api_version=1,tags_for_media=function() local t={} for i=1,33 do t[i]='a' end return t end}",
            "more than 32 tags",
        ),
        (
            "return {api_version=1,tags_for_media=function() while true do end end}",
            "instruction limit",
        ),
        (
            "return {api_version=1,tags_for_media=function() return {{name='theme::Bad',image=''}} end}",
            "relative image path",
        ),
        (
            "return {api_version=1,tags_for_media=function() return {{name='theme::Bad',description=42}} end}",
            "description must be a string",
        ),
    ] {
        install_tag_script(&mut g, script)?;
        g.rescan().await?;
        let status = g.get("/api/status").await?;
        assert_eq!(status["state"], "failed", "{status}");
        assert!(
            status["error"]
                .as_str()
                .is_some_and(|error| error.contains(message)),
            "{status}"
        );
        assert_eq!(
            g.get("/api/media?kind=video").await?["items"][0]["name"],
            "clip.mp4"
        );
    }
    Ok(())
}

#[sqlx::test]
async fn lua_script_path_and_source_size_are_checked(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .tag_script = Some("tags.lua".into());
    g.rescan().await?;
    assert!(
        g.get("/api/status").await?["error"]
            .as_str()
            .is_some_and(|error| error.contains("absolute path"))
    );
    install_tag_script(&mut g, &" ".repeat(256 * 1024 + 1))?;
    g.rescan().await?;
    assert!(
        g.get("/api/status").await?["error"]
            .as_str()
            .is_some_and(|error| error.contains("256 KiB"))
    );
    Ok(())
}

#[sqlx::test]
async fn lua_reads_sidecars_and_inspects_the_library(db: PgPool) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    let album = g.state.settings.source.join("Ada/Trip");
    fs::write(album.join("2.jpg.labels"), b"SKIPtravel")?;
    install_tag_script(
        &mut g,
        r#"
local root = assert(gallery.fs.stat("."))
assert(root.kind == "directory" and root.size == nil)
return {
    api_version = 1,
    tags_for_media = function(media)
        local sidecar = media.path .. ".labels"
        local metadata, err = gallery.fs.stat(sidecar)
        if metadata == nil then
            assert(err == "not_found")
            local data, read_error = gallery.fs.read(sidecar)
            assert(data == nil and read_error == "not_found")
            return {}
        end
        assert(metadata.kind == "file" and metadata.size == 10)
        local entries = assert(gallery.fs.list("Ada/Trip"))
        assert(#entries == 3 and entries[1] == "10.jpg" and entries[3] == "2.jpg.labels")
        assert(gallery.fs.read(sidecar) == "SKIPtravel")
        return {"sidecar::" .. assert(gallery.fs.read(sidecar, 6, 4))}
    end,
}
"#,
    )?;
    g.first_scan().await?;
    let scan = g.get("/api/status").await?;
    assert_eq!(scan["state"], "done", "{scan}");
    let options = g.get("/api/options?q=sidecar%3A%3Atravel").await?;
    let id = options["tags"][0]["id"].as_i64().expect("sidecar tag");
    let page = g.get(&format!("/api/media?tags={id}")).await?;
    assert_eq!(page["items"].as_array().expect("items").len(), 1);
    assert_eq!(page["items"][0]["name"], "2.jpg");
    Ok(())
}

#[cfg(unix)]
#[sqlx::test]
async fn lua_filesystem_rejects_escape_paths_and_limits_io(db: PgPool) -> Result<()> {
    use std::os::unix::ffi::OsStringExt as _;

    let mut g = Gallery::new(db).await?;
    fs::write(g.root.join("outside.txt"), "outside the media library")?;
    std::os::unix::fs::symlink(
        g.root.join("outside.txt"),
        g.state.settings.source.join("escape-file"),
    )?;
    std::os::unix::fs::symlink(&g.root, g.state.settings.source.join("escape-dir"))?;
    fs::write(g.state.settings.source.join("new.jpg"), b"new photo")?;
    let weird = g
        .state
        .settings
        .source
        .join("Ada/Trip")
        .join(std::ffi::OsString::from_vec(b"bad\xff.jpg".to_vec()));
    fs::write(weird, b"non UTF-8 name")?;
    let many = g.state.settings.source.join(".many");
    fs::create_dir(&many)?;
    for index in 0..1025 {
        fs::write(many.join(format!("{index:04}.txt")), b"")?;
    }
    for (operation, message) in [
        (r#"gallery.fs.read("../outside.txt")"#, "relative"),
        (r#"gallery.fs.stat("/outside.txt")"#, "relative"),
        (r#"gallery.fs.read("escape-file")"#, "regular file"),
        (
            r#"gallery.fs.stat("escape-file")"#,
            "regular file or directory",
        ),
        (r#"gallery.fs.list("escape-dir")"#, "directory"),
        (r#"gallery.fs.stat("escape-dir/outside.txt")"#, "directory"),
        (r#"gallery.fs.read(".", 1)"#, "regular file"),
        (r#"gallery.fs.read("Ada/Trip/2.jpg", 1048577)"#, "1 MiB"),
        (
            r#"for i=1,33 do gallery.fs.stat(".") end"#,
            "filesystem call limit",
        ),
        (
            r#"gallery.fs.list(".many")"#,
            "listing limit of 1024 entries",
        ),
    ] {
        install_tag_script(
            &mut g,
            &format!(
                "return {{api_version=1,tags_for_media=function() {operation}; return {{}} end}}"
            ),
        )?;
        g.rescan().await?;
        let scan = g.get("/api/status").await?;
        assert_eq!(scan["state"], "failed", "{scan}");
        assert!(
            scan["error"]
                .as_str()
                .is_some_and(|error| error.contains(message)),
            "{scan}"
        );
    }
    install_tag_script(
        &mut g,
        r#"
return {api_version=1,tags_for_media=function(media)
    local entries = assert(gallery.fs.list("Ada/Trip"))
    assert(#entries == 2 and entries[1] == "10.jpg" and entries[2] == "2.jpg")
    if media.name == "new.jpg" then return {"unicode::Listed"} end
    return {}
end}
"#,
    )?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    assert_eq!(
        g.get("/api/options?q=unicode%3A%3AListed").await?["tags"][0]["name"],
        "Listed"
    );
    Ok(())
}

#[sqlx::test]
async fn lua_descriptions_are_seeded_and_manual_descriptions_take_precedence(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    install_tag_script(
        &mut g,
        "return {api_version=1,tags_for_media=function() return {{name='theme::Trip',description='  From Lua  '},{name='person::Ada',description='Person biography'}} end}",
    )?;
    g.first_scan().await?;
    let tags = g.get("/api/tags?q=theme%3A%3ATrip").await?;
    let tag = tags["items"][0]["id"].as_i64().expect("tag ID");
    let url = format!("/api/tags/{tag}");
    assert_eq!(tags["items"][0]["description"], "From Lua");
    assert_eq!(g.get(&url).await?["description"], "From Lua");
    let media_id = g.id("2.jpg").await?;
    let labels = g.get(&format!("/api/asset/{media_id}/label")).await?;
    let ada = labels["people"]
        .as_array()
        .expect("people")
        .iter()
        .find(|person| person["name"] == "Ada")
        .expect("plugin person");
    assert_eq!(ada["description"], "Person biography");

    assert_eq!(
        g.post(&url, json!({"description":"Manual"}))
            .await?
            .status(),
        200
    );
    install_tag_script(
        &mut g,
        "return {api_version=1,tags_for_media=function() return {{name='theme::Trip',description='Updated from Lua'}} end}",
    )?;
    fs::write(g.state.settings.source.join("new.jpg"), b"new photo")?;
    g.rescan().await?;
    assert_eq!(g.get(&url).await?["description"], "Manual");
    assert_eq!(
        decode(g.post(&url, json!({"description":""})).await?).await?["description"],
        "From Lua"
    );

    Ok(())
}

#[sqlx::test]
async fn lua_description_priority_is_deterministic_and_failed_scans_keep_the_previous_text(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    fs::write(
        g.root.join("first.lua"),
        "return {api_version=1,tags_for_media=function() return {{name='Featured',description='0 from first plugin'}} end}",
    )?;
    let last = g.root.join("last.lua");
    fs::write(
        &last,
        "return {api_version=1,tags_for_media=function(media) return {{name='Featured',description=media.name=='2.jpg' and 'Z from last plugin' or 'A from last plugin'}} end}",
    )?;
    install_plugin_config(&mut g, &["first.lua", "last.lua"])?;
    g.first_scan().await?;
    let options = g.get("/api/options?q=Featured").await?;
    assert_eq!(options["tags"][0]["description"], "A from last plugin");
    let tag = options["tags"][0]["id"].as_i64().expect("tag ID");

    fs::write(
        last,
        "return {api_version=1,tags_for_media=function(media) return {{name='Featured',description=media.name=='invalid.jpg' and string.rep('x', 4001) or 'Pending change'}} end}",
    )?;
    fs::write(g.state.settings.source.join("invalid.jpg"), b"new photo")?;
    g.rescan().await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "failed");
    assert!(
        status["error"]
            .as_str()
            .is_some_and(|error| error.contains("4,000 characters"))
    );
    assert_eq!(
        g.get(&format!("/api/tags/{tag}")).await?["description"],
        "A from last plugin"
    );
    let pending: i64 = sqlx::query_scalar("SELECT count(*) FROM scan_lua_descriptions")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(pending, 0);
    Ok(())
}

#[sqlx::test]
async fn lua_tie_break_keeps_higher_priority_then_smaller_text(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let path: String = sqlx::query_scalar("SELECT path FROM media WHERE name='2.jpg'")
        .fetch_one(&g.state.db)
        .await?;
    let scan: i64 = sqlx::query_scalar("INSERT INTO scans(state) VALUES('done') RETURNING id")
        .fetch_one(&g.state.db)
        .await?;
    let mut connection = g.state.db.acquire().await?;
    for (image, description, priority) in [("z.jpg", "z", 2), ("a.jpg", "a", 2), ("0.jpg", "0", 1)]
    {
        let tag = Tag {
            namespace: "topic".into(),
            name: "Tie Break".into(),
            key: "name:tie break".into(),
            image: Some(image.into()),
            description: Some(description.into()),
            plugin_priority: priority,
        };
        let file = FileEntry {
            path: path.clone(),
            name: "2.jpg".into(),
            kind: crate::media::MediaKind::Image,
            bytes: 10,
            modified: 0,
            lua_tags: Some(vec![tag]),
            has_plugin_person: false,
            has_plugin_album: false,
        };
        apply_lua_tags(&mut connection, scan, &[file]).await?;
    }

    let cover: (String, i32) = sqlx::query_as(
        "SELECT c.path,c.plugin_priority FROM scan_lua_covers c
         JOIN tags t ON t.id=c.tag_id
         WHERE c.scan_id=$1 AND t.namespace='topic' AND t.name='Tie Break'",
    )
    .bind(scan)
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(cover, ("a.jpg".into(), 2));
    let description: (String, i32) = sqlx::query_as(
        "SELECT d.description,d.plugin_priority FROM scan_lua_descriptions d
         JOIN tags t ON t.id=d.tag_id
         WHERE d.scan_id=$1 AND t.namespace='topic' AND t.name='Tie Break'",
    )
    .bind(scan)
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(description, ("a".into(), 2));
    Ok(())
}

#[sqlx::test]
async fn lua_cover_uses_catalog_preview_and_keeps_manual_cover(db: PgPool) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    install_tag_script(
        &mut g,
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.path:match("^Ada/Trip/") then
        return {{name="theme::Featured",image=media.path}}
    end
    return {}
end}
"#,
    )?;
    g.first_scan().await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "done", "{status}");
    let tag = g.get("/api/options?q=theme%3A%3AFeatured").await?["tags"][0]["id"]
        .as_i64()
        .expect("tag ID");
    let chosen = g.id("10.jpg").await?;
    assert_eq!(
        tag_media::automatic_cover(&g.state, tag).await?,
        Some((chosen, 1))
    );
    let cache = crate::media::preview_path(&g.state, chosen, 1, crate::media::Variant::Grid, "");
    fs::create_dir_all(cache.parent().expect("cache path"))?;
    fs::write(cache, b"catalog preview")?;
    let url = format!("/api/tags/{tag}/cover");
    let cover_request = || {
        Request::get(&url)
            .header("cookie", &g.cookie)
            .body(Body::empty())
    };
    let response = g.request(cover_request()?).await?;
    assert_eq!(response.status(), 200);
    assert_eq!(to_bytes(response.into_body(), 64).await?, "catalog preview");

    let manual = [255, 216, 255, 4, 255, 217];
    let response = g
        .request(
            Request::post(&url)
                .header("cookie", &g.cookie)
                .header("x-gallery-request", "1")
                .body(Body::from(manual.to_vec()))?,
        )
        .await?;
    assert_eq!(response.status(), 200);
    g.rescan().await?;
    let response = g.request(cover_request()?).await?;
    assert_eq!(to_bytes(response.into_body(), 64).await?.as_ref(), manual);
    assert_eq!(
        g.post(&format!("{url}/reset"), json!({})).await?.status(),
        200
    );
    let response = g.request(cover_request()?).await?;
    assert_eq!(to_bytes(response.into_body(), 64).await?, "catalog preview");
    Ok(())
}

#[sqlx::test]
async fn lua_cover_accepts_an_unindexed_jpeg_and_keeps_previous_cover_on_failure(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    let image = [255, 216, 255, 1, 255, 217];
    fs::write(g.state.settings.source.join(".cover.jpg"), image)?;
    install_tag_script(
        &mut g,
        "return {api_version=1,tags_for_media=function() return {{name='Featured',image='.cover.jpg'}} end}",
    )?;
    g.first_scan().await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "done", "{status}");
    let tag = g.get("/api/options?q=Featured").await?["tags"][0]["id"]
        .as_i64()
        .expect("tag ID");
    let cover = tag_media::stored_cover(&g.state, tag)
        .await?
        .expect("Lua JPEG");
    assert_eq!(cover.image.as_deref(), Some(image.as_slice()));

    fs::write(g.state.settings.source.join(".cover.jpg"), b"broken JPEG")?;
    fs::remove_file(g.state.settings.source.join("Ada/clip.mp4"))?;
    fs::write(g.state.settings.source.join("new.jpg"), b"new photo")?;
    install_tag_script(
        &mut g,
        "return {api_version=1,tags_for_media=function() return {{name='New Cover',image='.cover.jpg'}} end}",
    )?;
    g.rescan().await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "failed", "{status}");
    assert!(
        status["error"]
            .as_str()
            .is_some_and(|error| error.contains("JPEG up to 1 MiB")),
        "{status}"
    );
    let cover = tag_media::stored_cover(&g.state, tag)
        .await?
        .expect("previous Lua JPEG");
    assert_eq!(cover.image.as_deref(), Some(image.as_slice()));
    assert_eq!(
        g.get("/api/media?kind=video").await?["items"][0]["name"],
        "clip.mp4"
    );
    let pending: i64 = sqlx::query_scalar("SELECT count(*) FROM scan_lua_covers")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(pending, 0);
    Ok(())
}

fn install_plugin_config(g: &mut Gallery, entries: &[&str]) -> Result<()> {
    let path = g.root.join("scan-plugins.json");
    fs::write(&path, serde_json::to_vec(&json!({"plugins":entries}))?)?;
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .scan_plugins_config = Some(path);
    Ok(())
}

fn set_plugins_only(g: &mut Gallery, enabled: bool) -> Result<()> {
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .scan_plugins_only = enabled;
    Ok(())
}

#[sqlx::test]
async fn plugins_run_in_config_order_and_share_previous_tags(db: PgPool) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    fs::write(
        g.root.join("first.lua"),
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.name == "2.jpg" then return {"rank::First", "rank::first"} end
    if media.name == "50%_off.jpg" then
        return {{name="theme::Ordered",image="Ada/Trip/10.jpg"}}
    end
    return {"general::Fallback"}
end}
"#,
    )?;
    fs::write(
        g.root.join("second.lua"),
        r#"
return {api_version=1,tags_for_media=function(media)
    if #media.tags == 1 and media.tags[1]:lower() == "rank::first" then
        return {{name="theme::Ordered",image=media.path}, "rank::Second"}
    end
    return {"general::Fallback"}
end}
"#,
    )?;
    // The configuration takes precedence over the legacy single-script setting.
    install_tag_script(&mut g, "invalid legacy Lua")?;
    install_plugin_config(&mut g, &["first.lua", "second.lua"])?;
    g.first_scan().await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "done", "{status}");
    let tag = g.get("/api/options?q=theme%3A%3AOrdered").await?["tags"][0]["id"]
        .as_i64()
        .expect("tag ID");
    assert_eq!(
        tag_media::automatic_cover(&g.state, tag).await?,
        Some((g.id("2.jpg").await?, 1))
    );
    let second = g.get("/api/options?q=rank%3A%3ASecond").await?["tags"][0]["id"]
        .as_i64()
        .expect("tag ID");
    let page = g.get(&format!("/api/media?tags={second}")).await?;
    assert_eq!(page["items"][0]["name"], "2.jpg");

    install_plugin_config(&mut g, &["second.lua", "first.lua"])?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    assert_eq!(
        tag_media::automatic_cover(&g.state, tag).await?,
        Some((g.id("2.jpg").await?, 1))
    );
    assert_eq!(
        g.get(&format!("/api/media?tags={second}")).await?["items"][0]["name"],
        "2.jpg"
    );
    Ok(())
}

#[sqlx::test]
async fn empty_plugin_config_disables_legacy_script_and_invalid_configs_fail(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    install_tag_script(&mut g, "invalid legacy Lua")?;
    install_plugin_config(&mut g, &[])?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    let config = g.root.join("scan-plugins.json");
    for (json, error) in [
        ("[]".into(), "Invalid scan plugin configuration JSON"),
        (r#"{"plugins":[""]}"#.into(), "paths must not be empty"),
        (r#"{"plugins":["missing.lua"]}"#.into(), "missing.lua"),
        (
            serde_json::to_string(&json!({"plugins":vec!["same.lua";17]}))?,
            "at most 16",
        ),
        (" ".repeat(64 * 1024 + 1), "64 KiB"),
    ] {
        fs::write(&config, json)?;
        g.rescan().await?;
        let status = g.get("/api/status").await?;
        assert_eq!(status["state"], "failed", "{status}");
        assert!(
            status["error"]
                .as_str()
                .is_some_and(|message| message.contains(error)),
            "{status}"
        );
    }
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .scan_plugins_config = Some(g.root.join("missing-plugins.json"));
    g.rescan().await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "failed", "{status}");
    assert!(
        status["error"]
            .as_str()
            .is_some_and(|message| message.contains("Could not open scan plugin configuration")),
        "{status}"
    );
    Ok(())
}

#[sqlx::test]
async fn changed_plugin_order_aborts_resuming_scan_before_reconciliation(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    fs::write(
        g.root.join("one.lua"),
        "return {api_version=1,tags_for_media=function() return {} end}",
    )?;
    fs::write(
        g.root.join("two.lua"),
        "return {api_version=1,tags_for_media=function() return {'Second'} end}",
    )?;
    install_plugin_config(&mut g, &["one.lua", "two.lua"])?;
    let revision = super::TagScripts::load(
        g.state.settings.scan_plugins_config.as_deref(),
        None,
        &g.state.settings.source,
    )
    .await?
    .revision;
    let id = queue(&g.state.db).await?;
    sqlx::query(
        "UPDATE scans SET state='running', lua_revision=$2, source_mounts=(SELECT mounts FROM gallery_setup) WHERE id=$1",
    )
        .bind(id)
        .bind(revision)
        .execute(&g.state.db)
        .await?;
    install_plugin_config(&mut g, &["two.lua", "one.lua"])?;
    fs::remove_file(g.state.settings.source.join("Ada/clip.mp4"))?;
    tick(&g.state).await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "failed");
    assert!(
        status["error"]
            .as_str()
            .is_some_and(|message| message.contains("plugins changed")),
        "{status}"
    );
    assert_eq!(
        g.get("/api/media?kind=video").await?["items"][0]["name"],
        "clip.mp4"
    );
    Ok(())
}

async fn tag_id(g: &Gallery, namespace: &str, name: &str) -> Result<Option<i64>> {
    Ok(
        sqlx::query_scalar(
            "SELECT id FROM tags WHERE namespace=$1 AND name=$2 ORDER BY id LIMIT 1",
        )
        .bind(namespace)
        .bind(name)
        .fetch_optional(&g.state.db)
        .await?,
    )
}

async fn assignment_names(g: &Gallery, file: &str, namespace: &str) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT t.name FROM media_tag_assignments r
         JOIN media m ON m.id=r.media_id JOIN tags t ON t.id=r.tag_id
         WHERE m.name=$1 AND t.namespace=$2 ORDER BY t.name",
    )
    .bind(file)
    .bind(namespace)
    .fetch_all(&g.state.db)
    .await?)
}

async fn album_source_paths(g: &Gallery, name: &str) -> Result<Vec<Option<String>>> {
    Ok(sqlx::query_scalar(
        "SELECT source_path FROM tags WHERE namespace='album' AND name=$1
         ORDER BY source_path NULLS LAST, id",
    )
    .bind(name)
    .fetch_all(&g.state.db)
    .await?)
}

#[sqlx::test]
async fn lua_namespace_fallback_matrix_is_evaluated_per_media(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let source = g.state.settings.source.clone();
    fs::create_dir_all(source.join("NoPlugins/Album"))?;
    fs::write(source.join("NoPlugins/Album/no.jpg"), b"no plugins")?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    assert_eq!(
        assignment_names(&g, "no.jpg", "person").await?,
        ["NoPlugins"]
    );
    assert_eq!(assignment_names(&g, "no.jpg", "album").await?, ["Album"]);
    assert_eq!(
        album_source_paths(&g, "Album").await?,
        [Some("NoPlugins/Album".into())]
    );

    for folder in [
        "Empty",
        "CustomOnly",
        "PersonOnly",
        "AlbumOnly",
        "Both",
        "PersonCustom",
        "AlbumCustom",
        "All",
        "Multiple",
    ] {
        fs::create_dir_all(source.join(folder).join("Album"))?;
    }
    for (folder, file) in [
        ("Empty", "empty.jpg"),
        ("CustomOnly", "custom.jpg"),
        ("PersonOnly", "person.jpg"),
        ("AlbumOnly", "album.jpg"),
        ("Both", "both.jpg"),
        ("PersonCustom", "person-custom.jpg"),
        ("AlbumCustom", "album-custom.jpg"),
        ("All", "all.jpg"),
        ("Multiple", "multiple.jpg"),
    ] {
        fs::write(source.join(folder).join("Album").join(file), b"photo")?;
    }
    install_tag_script(
        &mut g,
        r#"
return {api_version=1,tags_for_media=function(media)
    local n=media.name
    if n=="custom.jpg" then return {"theme::Only"} end
    if n=="person.jpg" then return {"person::PluginPerson"} end
    if n=="album.jpg" then return {"album::PluginAlbum"} end
    if n=="both.jpg" then return {"person::BothPerson","album::BothAlbum"} end
    if n=="person-custom.jpg" then return {"person::CustomPerson","theme::Share"} end
    if n=="album-custom.jpg" then return {"album::CustomAlbum","theme::Share"} end
    if n=="all.jpg" then return {"person::AllPerson","album::AllAlbum","theme::Share"} end
    if n=="multiple.jpg" then return {"person::One","person::Two","album::First","album::Second"} end
    return {}
end}
"#,
    )?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");

    let cases = [
        (
            "empty.jpg",
            "Empty",
            &["Empty"][..],
            &["Album"][..],
            &[][..],
        ),
        (
            "custom.jpg",
            "CustomOnly",
            &["CustomOnly"],
            &["Album"],
            &["Only"],
        ),
        (
            "person.jpg",
            "PersonOnly",
            &["PluginPerson"],
            &["Album"],
            &[],
        ),
        (
            "album.jpg",
            "AlbumOnly",
            &["AlbumOnly"],
            &["PluginAlbum"],
            &[],
        ),
        ("both.jpg", "Both", &["BothPerson"], &["BothAlbum"], &[]),
        (
            "person-custom.jpg",
            "PersonCustom",
            &["CustomPerson"],
            &["Album"],
            &["Share"],
        ),
        (
            "album-custom.jpg",
            "AlbumCustom",
            &["AlbumCustom"],
            &["CustomAlbum"],
            &["Share"],
        ),
        ("all.jpg", "All", &["AllPerson"], &["AllAlbum"], &["Share"]),
        (
            "multiple.jpg",
            "Multiple",
            &["One", "Two"],
            &["First", "Second"],
            &[],
        ),
    ];
    for (file, folder, people, albums, tags) in cases {
        let id = g.id(file).await?;
        let labels = g.get(&format!("/api/asset/{id}/label")).await?;
        assert_eq!(
            assignment_names(&g, file, "person").await?,
            people,
            "{file}"
        );
        assert_eq!(assignment_names(&g, file, "album").await?, albums, "{file}");
        assert_eq!(assignment_names(&g, file, "theme").await?, tags, "{file}");
        let built_in_person = !people.iter().any(|name| *name != folder);
        if built_in_person {
            assert_eq!(labels["inferred_person"]["name"], folder, "{file}");
        } else {
            assert!(labels["inferred_person"].is_null(), "{file}");
        }
    }
    assert_eq!(
        album_source_paths(&g, "Album").await?,
        [
            Some("CustomOnly/Album".into()),
            Some("Empty/Album".into()),
            Some("NoPlugins/Album".into()),
            Some("PersonCustom/Album".into()),
            Some("PersonOnly/Album".into()),
        ]
    );
    for suppressed_person in ["PersonOnly", "Both", "PersonCustom", "All", "Multiple"] {
        assert_eq!(
            tag_id(&g, "person", suppressed_person).await?,
            None,
            "{suppressed_person}"
        );
    }
    for suppressed_album in [
        "AlbumOnly/Album",
        "Both/Album",
        "AlbumCustom/Album",
        "All/Album",
        "Multiple/Album",
    ] {
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM tags WHERE source_path=$1")
            .bind(suppressed_album)
            .fetch_one(&g.state.db)
            .await?;
        assert_eq!(count, 0, "{suppressed_album}");
    }
    for fixture_album in [
        "Empty/Album",
        "CustomOnly/Album",
        "PersonOnly/Album",
        "PersonCustom/Album",
    ] {
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM tags WHERE source_path=$1")
            .bind(fixture_album)
            .fetch_one(&g.state.db)
            .await?;
        assert_eq!(count, 1, "{fixture_album}");
    }
    for plugin_album in [
        "PluginAlbum",
        "BothAlbum",
        "CustomAlbum",
        "AllAlbum",
        "First",
        "Second",
    ] {
        assert!(
            !album_source_paths(&g, plugin_album)
                .await?
                .iter()
                .any(Option::is_some),
            "{plugin_album}"
        );
    }

    let plugin_person = tag_id(&g, "person", "PluginPerson").await?.expect("person");
    let page = g.get(&format!("/api/media?person={plugin_person}")).await?;
    assert_eq!(page["items"].as_array().expect("items").len(), 1);
    assert_eq!(page["items"][0]["name"], "person.jpg");
    let albums = g
        .get(&format!("/api/albums?person={plugin_person}"))
        .await?;
    assert_eq!(albums["items"][0]["name"], "Album");
    assert_eq!(albums["items"][0]["source_path"], "PersonOnly/Album");

    let album_person = tag_id(&g, "person", "AlbumOnly").await?.expect("person");
    let albums = g.get(&format!("/api/albums?person={album_person}")).await?;
    assert_eq!(albums["items"][0]["name"], "PluginAlbum");
    assert!(albums["items"][0]["source_path"].is_null());
    let person_option = g.get("/api/tags?scope=person&q=AlbumOnly").await?;
    assert_eq!(person_option["items"][0]["album_count"], 1);

    let custom_person = tag_id(&g, "person", "CustomPerson").await?.expect("person");
    assert_eq!(
        g.get(&format!("/api/albums?person={custom_person}"))
            .await?["items"][0]["source_path"],
        "PersonCustom/Album"
    );
    let album_custom_person = tag_id(&g, "person", "AlbumCustom").await?.expect("person");
    assert_eq!(
        g.get(&format!("/api/albums?person={album_custom_person}"))
            .await?["items"][0]["name"],
        "CustomAlbum"
    );

    for person in ["One", "Two"] {
        let id = tag_id(&g, "person", person).await?.expect("person");
        let media = g.get(&format!("/api/media?person={id}")).await?;
        assert_eq!(media["items"].as_array().expect("items").len(), 1);
        assert_eq!(media["items"][0]["name"], "multiple.jpg");
        let person_albums = g.get(&format!("/api/albums?person={id}")).await?;
        let mut names: Vec<_> = person_albums["items"]
            .as_array()
            .expect("albums")
            .iter()
            .map(|album| album["name"].as_str().expect("album name"))
            .collect();
        names.sort_unstable();
        assert_eq!(names, ["First", "Second"]);
    }
    for album in ["First", "Second"] {
        let id = tag_id(&g, "album", album).await?.expect("album");
        let media = g.get(&format!("/api/media?album={id}")).await?;
        assert_eq!(media["items"][0]["name"], "multiple.jpg");
        let gallery = g.get(&format!("/api/media?gallery={id}")).await?;
        assert_eq!(gallery["items"][0]["name"], "multiple.jpg");
        let multiple = g.id("multiple.jpg").await?;
        assert_eq!(
            tag_media::automatic_cover(&g.state, id).await?,
            Some((multiple, 1))
        );
    }
    let one_id = tag_id(&g, "person", "One").await?.expect("person");
    assert!(
        tag_media::automatic_cover(&g.state, one_id)
            .await?
            .is_some()
    );
    Ok(())
}

#[sqlx::test]
async fn lua_plugins_accumulate_in_order_and_deduplicate_tags(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let source = g.state.settings.source.clone();
    fs::create_dir_all(source.join("Order/Album"))?;
    for file in ["one.jpg", "two.jpg", "three.jpg", "four.jpg"] {
        fs::write(source.join("Order/Album").join(file), b"photo")?;
    }
    fs::write(
        g.root.join("first.lua"),
        r#"
return {api_version=1,tags_for_media=function(media)
    local n=media.name
    if n=="two.jpg" then return {"person::Earlier"} end
    if n=="three.jpg" then return {"person::FromFirst","theme::Earlier"} end
    if n=="four.jpg" then return {"theme::Dup","person::Shared"} end
    return {}
end}
"#,
    )?;
    fs::write(
        g.root.join("second.lua"),
        r#"
return {api_version=1,tags_for_media=function(media)
    local n=media.name
    if n=="one.jpg" then return {"person::Later","theme::OnlyLater"} end
    if n=="two.jpg" then return {"album::LaterAlbum"} end
    if n=="three.jpg" then
        for _,tag in ipairs(media.tags) do
            if tag=="person::FromFirst" then return {"album::FromSecond"} end
        end
    end
    if n=="four.jpg" then return {"Theme::dup","person::shared","theme::Extra"} end
    return {}
end}
"#,
    )?;
    install_plugin_config(&mut g, &["first.lua", "second.lua"])?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");

    assert_eq!(assignment_names(&g, "one.jpg", "person").await?, ["Later"]);
    assert_eq!(assignment_names(&g, "one.jpg", "album").await?, ["Album"]);
    assert_eq!(
        assignment_names(&g, "one.jpg", "theme").await?,
        ["OnlyLater"]
    );
    assert_eq!(
        assignment_names(&g, "two.jpg", "person").await?,
        ["Earlier"]
    );
    assert_eq!(
        assignment_names(&g, "two.jpg", "album").await?,
        ["LaterAlbum"]
    );
    assert_eq!(
        assignment_names(&g, "three.jpg", "person").await?,
        ["FromFirst"]
    );
    assert_eq!(
        assignment_names(&g, "three.jpg", "album").await?,
        ["FromSecond"]
    );
    assert_eq!(
        assignment_names(&g, "three.jpg", "theme").await?,
        ["Earlier"]
    );
    assert_eq!(
        assignment_names(&g, "four.jpg", "person").await?,
        ["Shared"]
    );
    assert_eq!(assignment_names(&g, "four.jpg", "album").await?, ["Album"]);
    let four_tags = assignment_names(&g, "four.jpg", "theme").await?;
    assert_eq!(four_tags.len(), 2, "{four_tags:?}");
    assert!(four_tags.contains(&"Extra".into()));
    assert_eq!(
        four_tags
            .iter()
            .filter(|tag| tag.eq_ignore_ascii_case("dup"))
            .count(),
        1
    );
    assert_eq!(tag_id(&g, "person", "Order").await?, None);
    let later = tag_id(&g, "person", "Later").await?.expect("person");
    assert_eq!(
        g.get(&format!("/api/albums?person={later}")).await?["items"][0]["source_path"],
        "Order/Album"
    );
    let earlier = tag_id(&g, "person", "Earlier").await?.expect("person");
    assert_eq!(
        g.get(&format!("/api/albums?person={earlier}")).await?["items"][0]["name"],
        "LaterAlbum"
    );
    let built_in_album =
        sqlx::query_scalar::<_, i64>("SELECT id FROM tags WHERE source_path='Order/Album'")
            .fetch_one(&g.state.db)
            .await?;
    let assigned = g.get(&format!("/api/media?album={built_in_album}")).await?;
    let names: Vec<_> = assigned["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["name"].as_str().expect("name"))
        .collect();
    assert_eq!(names, ["four.jpg", "one.jpg"]);
    Ok(())
}

#[sqlx::test]
async fn lua_mixed_fallbacks_in_one_batch_keep_relationships_separate(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let source = g.state.settings.source.clone();
    fs::create_dir_all(source.join("Mixed/Album"))?;
    for file in ["a.jpg", "b.jpg", "c.jpg", "d.jpg"] {
        fs::write(source.join("Mixed/Album").join(file), b"photo")?;
    }
    install_tag_script(
        &mut g,
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.name=="a.jpg" then return {"person::Visitor","theme::Custom"} end
    if media.name=="b.jpg" then return {"album::Public"} end
    if media.name=="d.jpg" then return {"person::Guest","album::Special"} end
    return {}
end}
"#,
    )?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");

    assert_eq!(assignment_names(&g, "a.jpg", "person").await?, ["Visitor"]);
    assert_eq!(assignment_names(&g, "a.jpg", "album").await?, ["Album"]);
    assert_eq!(assignment_names(&g, "a.jpg", "theme").await?, ["Custom"]);
    assert_eq!(assignment_names(&g, "b.jpg", "person").await?, ["Mixed"]);
    assert_eq!(assignment_names(&g, "b.jpg", "album").await?, ["Public"]);
    assert_eq!(assignment_names(&g, "c.jpg", "person").await?, ["Mixed"]);
    assert_eq!(assignment_names(&g, "c.jpg", "album").await?, ["Album"]);
    assert_eq!(assignment_names(&g, "d.jpg", "person").await?, ["Guest"]);
    assert_eq!(assignment_names(&g, "d.jpg", "album").await?, ["Special"]);

    let mixed = tag_id(&g, "person", "Mixed").await?.expect("person");
    let visitor = tag_id(&g, "person", "Visitor").await?.expect("person");
    let guest = tag_id(&g, "person", "Guest").await?.expect("person");
    let built_in_album =
        sqlx::query_scalar::<_, i64>("SELECT id FROM tags WHERE source_path='Mixed/Album'")
            .fetch_one(&g.state.db)
            .await?;
    let public = tag_id(&g, "album", "Public").await?.expect("album");
    let special = tag_id(&g, "album", "Special").await?.expect("album");

    let album_for = |person: i64| {
        let g = &g;
        async move {
            let page = g.get(&format!("/api/albums?person={person}")).await?;
            let mut ids: Vec<i64> = page["items"]
                .as_array()
                .expect("albums")
                .iter()
                .filter_map(|album| album["id"].as_i64())
                .collect();
            ids.sort_unstable();
            Ok::<_, anyhow::Error>(ids)
        }
    };
    let mut mixed_albums = album_for(mixed).await?;
    let mut expected_mixed = vec![built_in_album, public];
    expected_mixed.sort_unstable();
    mixed_albums.retain(|id| *id == built_in_album || *id == public);
    assert_eq!(mixed_albums, expected_mixed);
    assert_eq!(album_for(visitor).await?, [built_in_album]);
    assert_eq!(album_for(guest).await?, [special]);

    let album_media = g.get(&format!("/api/media?album={built_in_album}")).await?;
    let names: Vec<_> = album_media["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["name"].as_str().expect("name"))
        .collect();
    assert_eq!(names, ["a.jpg", "c.jpg"]);
    for (file, expected_people, expected_inferred) in [
        ("a.jpg", vec!["Visitor"], None),
        ("b.jpg", vec![], Some("Mixed")),
        ("c.jpg", vec![], Some("Mixed")),
        ("d.jpg", vec!["Guest"], None),
    ] {
        let id = g.id(file).await?;
        let labels = g.get(&format!("/api/asset/{id}/label")).await?;
        let people: Vec<_> = labels["people"]
            .as_array()
            .expect("people")
            .iter()
            .map(|person| person["name"].as_str().expect("name"))
            .collect();
        assert_eq!(people, expected_people, "{file}");
        assert_eq!(
            labels["inferred_person"]["name"].as_str(),
            expected_inferred,
            "{file}"
        );
    }
    let counts = g.get("/api/tags?scope=person&q=Mixed").await?;
    assert_eq!(counts["items"][0]["album_count"], 2);
    let counts = g.get("/api/tags?scope=person&q=Visitor").await?;
    assert_eq!(counts["items"][0]["album_count"], 1);
    Ok(())
}

#[sqlx::test]
async fn lua_fallback_handles_nested_directories_and_multiple_mounts(db: PgPool) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    let mountinfo = g.root.join("mountinfo");
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .mountinfo = Some(mountinfo.clone());
    let source = g.state.settings.source.clone();
    fs::create_dir_all(source.join("m1/Ada/Trip/Nested"))?;
    fs::write(source.join("m1/Ada/Trip/Nested/deep.jpg"), b"deep")?;
    fs::write(source.join("m1/root.jpg"), b"mounted root")?;
    fs::create_dir_all(source.join("m2/Ada/Trip"))?;
    fs::write(source.join("m2/Ada/Trip/second.jpg"), b"second")?;
    fs::write(source.join("m2/Ada/direct.jpg"), b"direct")?;
    fs::create_dir_all(source.join("m2/Sam/Trip"))?;
    fs::write(source.join("m2/Sam/Trip/same.jpg"), b"same")?;
    let mount = |name| {
        format!(
            "1 0 0:1 /{name} {}/{name} ro - ext4 /dev/example ro\n",
            source.display()
        )
    };
    fs::write(&mountinfo, format!("{}{}", mount("m1"), mount("m2")))?;
    install_tag_script(
        &mut g,
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.name=="deep.jpg" then return {"person::NestedPerson"} end
    if media.name=="second.jpg" then return {"album::MountAlbum"} end
    if media.name=="root.jpg" then return {"theme::Root"} end
    return {}
end}
"#,
    )?;
    assert_eq!(g.post("/api/setup", json!({})).await?.status(), 200);
    tick(&g.state).await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");

    assert_eq!(
        assignment_names(&g, "deep.jpg", "person").await?,
        ["NestedPerson"]
    );
    assert_eq!(assignment_names(&g, "deep.jpg", "album").await?, ["Trip"]);
    let deep_album = sqlx::query_scalar::<_, String>(
        "SELECT a.source_path FROM media_tags r JOIN media m ON m.id=r.media_id
         JOIN tags a ON a.id=r.tag_id AND a.namespace='album' WHERE m.name='deep.jpg'",
    )
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(deep_album, "m1/Ada/Trip");
    assert_eq!(assignment_names(&g, "second.jpg", "person").await?, ["Ada"]);
    assert_eq!(
        assignment_names(&g, "second.jpg", "album").await?,
        ["MountAlbum"]
    );
    assert_eq!(assignment_names(&g, "direct.jpg", "person").await?, ["Ada"]);
    assert!(
        assignment_names(&g, "direct.jpg", "album")
            .await?
            .is_empty()
    );
    assert_eq!(assignment_names(&g, "same.jpg", "person").await?, ["Sam"]);
    assert_eq!(assignment_names(&g, "same.jpg", "album").await?, ["Trip"]);
    assert_eq!(assignment_names(&g, "root.jpg", "theme").await?, ["Root"]);
    assert!(assignment_names(&g, "root.jpg", "person").await?.is_empty());
    assert!(assignment_names(&g, "root.jpg", "album").await?.is_empty());

    let paths = album_source_paths(&g, "Trip").await?;
    assert_eq!(
        paths,
        [Some("m1/Ada/Trip".into()), Some("m2/Sam/Trip".into())]
    );
    let mount_album = tag_id(&g, "album", "MountAlbum").await?.expect("album");
    let albums = g
        .get(&format!(
            "/api/albums?person={}",
            tag_id(&g, "person", "Ada").await?.expect("person")
        ))
        .await?;
    let ids: Vec<_> = albums["items"]
        .as_array()
        .expect("albums")
        .iter()
        .filter_map(|album| album["id"].as_i64())
        .collect();
    assert!(ids.contains(&mount_album));
    let nested_person = tag_id(&g, "person", "NestedPerson").await?.expect("person");
    let albums = g
        .get(&format!("/api/albums?person={nested_person}"))
        .await?;
    assert_eq!(albums["items"][0]["source_path"], "m1/Ada/Trip");
    Ok(())
}

#[sqlx::test]
async fn lua_root_and_person_directory_files_use_available_structure(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let source = g.state.settings.source.clone();
    fs::create_dir_all(source.join("Direct"))?;
    for file in ["direct.jpg", "album.jpg", "person.jpg"] {
        fs::write(source.join("Direct").join(file), b"photo")?;
    }
    for file in ["root-empty.jpg", "root-person.jpg", "root-album.jpg"] {
        fs::write(source.join(file), b"photo")?;
    }
    install_tag_script(
        &mut g,
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.name=="album.jpg" then return {"album::Solo"} end
    if media.name=="person.jpg" then return {"person::Other"} end
    if media.name=="root-person.jpg" then return {"person::RootP"} end
    if media.name=="root-album.jpg" then return {"album::RootA","theme::Root"} end
    return {}
end}
"#,
    )?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");

    assert_eq!(
        assignment_names(&g, "direct.jpg", "person").await?,
        ["Direct"]
    );
    assert!(
        assignment_names(&g, "direct.jpg", "album")
            .await?
            .is_empty()
    );
    assert_eq!(
        assignment_names(&g, "album.jpg", "person").await?,
        ["Direct"]
    );
    assert_eq!(assignment_names(&g, "album.jpg", "album").await?, ["Solo"]);
    assert_eq!(
        assignment_names(&g, "person.jpg", "person").await?,
        ["Other"]
    );
    assert!(
        assignment_names(&g, "person.jpg", "album")
            .await?
            .is_empty()
    );
    assert!(
        assignment_names(&g, "root-empty.jpg", "person")
            .await?
            .is_empty()
    );
    assert!(
        assignment_names(&g, "root-empty.jpg", "album")
            .await?
            .is_empty()
    );
    assert_eq!(
        assignment_names(&g, "root-person.jpg", "person").await?,
        ["RootP"]
    );
    assert_eq!(
        assignment_names(&g, "root-album.jpg", "album").await?,
        ["RootA"]
    );
    assert_eq!(
        assignment_names(&g, "root-album.jpg", "theme").await?,
        ["Root"]
    );

    let direct = tag_id(&g, "person", "Direct").await?.expect("person");
    let direct_media = g.get(&format!("/api/media?person={direct}")).await?;
    let mut names: Vec<_> = direct_media["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["name"].as_str().expect("name"))
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["album.jpg", "direct.jpg"]);
    let solo = tag_id(&g, "album", "Solo").await?.expect("album");
    assert_eq!(
        g.get(&format!("/api/albums?person={direct}")).await?["items"][0]["id"],
        solo
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM tags WHERE source_path='Direct/Album'")
            .fetch_one(&g.state.db)
            .await?,
        0
    );
    let root_album = tag_id(&g, "album", "RootA").await?.expect("album");
    let page = g.get(&format!("/api/media?gallery={root_album}")).await?;
    assert_eq!(page["items"][0]["name"], "root-album.jpg");
    Ok(())
}

#[sqlx::test]
async fn lua_plugins_preserve_existing_manual_assignments(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let existing = g.id("2.jpg").await?;
    let manual_person = catalog::create_person(&g.state, "Manual Person").await?.id;
    let manual_tag = catalog::create_tag(&g.state, "theme", "Manual").await?.id;
    assert_eq!(
        g.post(
            &format!("/api/asset/{existing}/label"),
            json!({"person_id":manual_person,"tag_id":manual_tag})
        )
        .await?
        .status(),
        200
    );
    let album = g.album().await?;
    let album_guest = catalog::create_person(&g.state, "Album Guest").await?.id;
    assert_eq!(
        g.post(
            &format!("/api/album/{album}/label"),
            json!({"person_id":album_guest,"tag":"theme::Album Manual"})
        )
        .await?
        .status(),
        200
    );
    let source = g.state.settings.source.clone();
    fs::write(source.join("Ada/Trip/plugin.jpg"), b"plugin photo")?;
    install_tag_script(
        &mut g,
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.name=="plugin.jpg" then
        return {"person::Visitor","album::PluginTrip","theme::PluginTag"}
    end
    return {}
end}
"#,
    )?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");

    let labels = g.get(&format!("/api/asset/{existing}/label")).await?;
    let people: Vec<_> = labels["people"]
        .as_array()
        .expect("people")
        .iter()
        .map(|person| person["id"].as_i64().expect("id"))
        .collect();
    assert!(people.contains(&manual_person));
    assert!(
        labels["tags"]
            .as_array()
            .expect("tags")
            .iter()
            .any(|tag| tag["id"].as_i64() == Some(manual_tag))
    );
    let album_labels = g.get(&format!("/api/album/{album}/label")).await?;
    let album_people: Vec<_> = album_labels["people"]
        .as_array()
        .expect("people")
        .iter()
        .map(|person| person["id"].as_i64().expect("id"))
        .collect();
    assert!(album_people.contains(&album_guest));
    assert!(
        album_labels["tags"]
            .as_array()
            .expect("tags")
            .iter()
            .any(|tag| tag["name"] == "Album Manual")
    );

    let plugin_media = g.id("plugin.jpg").await?;
    assert_eq!(
        assignment_names(&g, "plugin.jpg", "person").await?,
        ["Visitor"]
    );
    assert_eq!(
        assignment_names(&g, "plugin.jpg", "album").await?,
        ["PluginTrip"]
    );
    assert_eq!(
        assignment_names(&g, "plugin.jpg", "theme").await?,
        ["PluginTag"]
    );
    let labels = g.get(&format!("/api/asset/{plugin_media}/label")).await?;
    assert!(labels["inferred_person"].is_null());
    let visitor = tag_id(&g, "person", "Visitor").await?.expect("person");
    assert_eq!(
        g.post(
            &format!("/api/asset/{plugin_media}/label"),
            json!({"person_id":visitor,"remove":true})
        )
        .await?
        .status(),
        200
    );
    g.rescan().await?;
    assert!(
        assignment_names(&g, "plugin.jpg", "person")
            .await?
            .is_empty()
    );
    assert_eq!(
        assignment_names(&g, "plugin.jpg", "album").await?,
        ["PluginTrip"]
    );
    Ok(())
}

#[sqlx::test]
async fn lua_plugin_runtime_errors_fail_the_scan_without_reconciliation(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let source = g.state.settings.source.clone();
    fs::create_dir_all(source.join("Errors/Album"))?;
    fs::write(source.join("Errors/Album/new.jpg"), b"new photo")?;
    fs::remove_file(source.join("Ada/clip.mp4"))?;
    install_tag_script(
        &mut g,
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.name=="new.jpg" then error("plugin execution failed") end
    return {}
end}
"#,
    )?;
    g.rescan().await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "failed", "{status}");
    assert!(
        status["error"]
            .as_str()
            .is_some_and(|error| error.contains("plugin execution failed")),
        "{status}"
    );
    assert_eq!(
        g.get("/api/media?kind=video").await?["items"][0]["name"],
        "clip.mp4"
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM media WHERE name='new.jpg'")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(count, 0);
    Ok(())
}

#[sqlx::test]
async fn lua_rebuild_applies_namespace_fallback_and_imports_empty_results(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let old_id = g.id("2.jpg").await?;
    install_tag_script(
        &mut g,
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.name=="10.jpg" then return {"person::RebuildP","album::RebuildA","site::RebuildSite"} end
    if media.name=="50%_off.jpg" then return {"person::RebuildOnly","site::RebuildSite"} end
    if media.name=="clip.mp4" then return {"theme::Video","site::VideoSite"} end
    return {}
end}
"#,
    )?;
    let request = json!({"confirmed":true,"confirmation":"REBUILD"});
    assert_eq!(g.post("/api/scan/rebuild", request).await?.status(), 200);
    tick(&g.state).await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "done", "{status}");
    assert_eq!(status["rebuild"], true);
    assert_ne!(g.id("2.jpg").await?, old_id);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM media")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(count, 4);
    assert_eq!(assignment_names(&g, "2.jpg", "person").await?, ["Ada"]);
    assert_eq!(assignment_names(&g, "2.jpg", "album").await?, ["Trip"]);
    assert_eq!(
        assignment_names(&g, "10.jpg", "person").await?,
        ["RebuildP"]
    );
    assert_eq!(assignment_names(&g, "10.jpg", "album").await?, ["RebuildA"]);
    assert_eq!(
        assignment_names(&g, "50%_off.jpg", "person").await?,
        ["RebuildOnly"]
    );
    assert_eq!(
        assignment_names(&g, "50%_off.jpg", "album").await?,
        ["Trip"]
    );
    assert_eq!(assignment_names(&g, "clip.mp4", "person").await?, ["Ada"]);
    assert_eq!(assignment_names(&g, "clip.mp4", "theme").await?, ["Video"]);
    assert!(assignment_names(&g, "clip.mp4", "album").await?.is_empty());
    assert_eq!(tag_id(&g, "person", "Sam").await?, None);
    assert_eq!(
        album_source_paths(&g, "Trip").await?,
        [Some("Ada/Trip".into()), Some("Sam/Trip".into())]
    );
    let rebuild_person = tag_id(&g, "person", "RebuildP").await?.expect("person");
    let albums = g
        .get(&format!("/api/albums?person={rebuild_person}"))
        .await?;
    assert_eq!(albums["items"][0]["name"], "RebuildA");
    let rebuild_only = tag_id(&g, "person", "RebuildOnly").await?.expect("person");
    assert_eq!(
        g.get(&format!("/api/albums?person={rebuild_only}")).await?["items"][0]["source_path"],
        "Sam/Trip"
    );
    let rebuild_site = tag_id(&g, "site", "RebuildSite").await?.expect("site");
    let video_site = tag_id(&g, "site", "VideoSite").await?.expect("site");
    let sites = g.get("/api/sites").await?;
    let sites = sites["items"].as_array().expect("sites");
    let album_count = |id: i64| {
        sites
            .iter()
            .find(|site| site["id"] == id)
            .expect("site entry")["album_count"]
            .as_i64()
            .expect("album count")
    };
    assert_eq!(album_count(rebuild_site), 2);
    assert_eq!(album_count(video_site), 0);
    Ok(())
}

#[sqlx::test]
async fn lua_plugin_assignments_survive_source_outage_and_recovery(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let source = g.state.settings.source.clone();
    fs::create_dir_all(source.join("Outage/Album"))?;
    fs::write(source.join("Outage/Album/plugin.jpg"), b"plugin photo")?;
    install_tag_script(
        &mut g,
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.name=="plugin.jpg" then return {"person::OutageP","album::OutageA"} end
    return {}
end}
"#,
    )?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    let id = g.id("plugin.jpg").await?;
    assert_eq!(
        assignment_names(&g, "plugin.jpg", "person").await?,
        ["OutageP"]
    );
    assert_eq!(
        assignment_names(&g, "plugin.jpg", "album").await?,
        ["OutageA"]
    );
    let offline = g.root.join("offline");
    fs::rename(&source, &offline)?;
    fs::create_dir(&source)?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "failed");
    assert_eq!(g.get("/api/status").await?["source_online"], false);
    assert_eq!(g.id("plugin.jpg").await?, id);
    assert_eq!(
        assignment_names(&g, "plugin.jpg", "person").await?,
        ["OutageP"]
    );
    assert_eq!(
        assignment_names(&g, "plugin.jpg", "album").await?,
        ["OutageA"]
    );
    fs::remove_dir(&source)?;
    fs::rename(&offline, &source)?;
    fs::write(source.join("Outage/Album/fallback.jpg"), b"fallback photo")?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    assert_eq!(g.id("plugin.jpg").await?, id);
    assert_eq!(
        assignment_names(&g, "fallback.jpg", "person").await?,
        ["Outage"]
    );
    assert_eq!(
        assignment_names(&g, "fallback.jpg", "album").await?,
        ["Album"]
    );
    let outage_person = tag_id(&g, "person", "OutageP").await?.expect("person");
    let albums = g
        .get(&format!("/api/albums?person={outage_person}"))
        .await?;
    assert_eq!(albums["items"][0]["name"], "OutageA");
    Ok(())
}

#[sqlx::test]
async fn default_mode_keeps_folder_classification_for_empty_plugin_results(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    set_plugins_only(&mut g, false)?;
    install_tag_script(
        &mut g,
        "return {api_version=1,tags_for_media=function() return {} end}",
    )?;
    g.first_scan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    assert_eq!(assignment_names(&g, "2.jpg", "person").await?, ["Ada"]);
    assert_eq!(assignment_names(&g, "2.jpg", "album").await?, ["Trip"]);
    assert_eq!(assignment_names(&g, "clip.mp4", "person").await?, ["Ada"]);
    assert!(assignment_names(&g, "clip.mp4", "album").await?.is_empty());
    Ok(())
}

#[sqlx::test]
async fn plugins_only_without_plugins_imports_unassigned_across_scans_and_rebuild(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    set_plugins_only(&mut g, true)?;
    g.first_scan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    let media_count = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM media")
            .fetch_one(&g.state.db)
            .await
    };
    let assignment_count = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM media_tags")
            .fetch_one(&g.state.db)
            .await
    };
    assert_eq!(media_count().await?, 4);
    assert_eq!(assignment_count().await?, 0);
    assert_eq!(
        assignment_names(&g, "2.jpg", "person").await?,
        Vec::<String>::new()
    );
    assert_eq!(
        assignment_names(&g, "2.jpg", "album").await?,
        Vec::<String>::new()
    );
    assert_eq!(
        assignment_names(&g, "clip.mp4", "site").await?,
        Vec::<String>::new()
    );

    let source = g.state.settings.source.clone();
    fs::write(source.join("Ada/Trip/scheduled.jpg"), b"scheduled photo")?;
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .scan_interval = Duration::from_secs(1);
    sqlx::query("UPDATE scans SET finished_at=now()-interval '5 seconds'")
        .execute(&g.state.db)
        .await?;
    tick(&g.state).await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    assert_eq!(media_count().await?, 5);
    assert_eq!(assignment_count().await?, 0);
    assert_eq!(
        assignment_names(&g, "scheduled.jpg", "album").await?,
        Vec::<String>::new()
    );

    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .scan_interval = Duration::ZERO;
    fs::write(source.join("Sam/Trip/manual.jpg"), b"manual photo")?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    assert_eq!(media_count().await?, 6);
    assert_eq!(assignment_count().await?, 0);
    assert_eq!(
        assignment_names(&g, "manual.jpg", "person").await?,
        Vec::<String>::new()
    );

    let old_id = g.id("2.jpg").await?;
    let request = json!({"confirmed":true,"confirmation":"REBUILD"});
    assert_eq!(g.post("/api/scan/rebuild", request).await?.status(), 200);
    tick(&g.state).await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "done", "{status}");
    assert_eq!(status["rebuild"], true);
    assert_ne!(g.id("2.jpg").await?, old_id);
    assert_eq!(media_count().await?, 6);
    assert_eq!(assignment_count().await?, 0);
    let labels = g
        .get(&format!("/api/asset/{}/label", g.id("2.jpg").await?))
        .await?;
    assert!(labels["inferred_person"].is_null());
    assert!(labels["tags"].as_array().expect("tags").is_empty());
    Ok(())
}

#[sqlx::test]
async fn plugins_only_uses_multiple_plugins_in_order_and_keeps_manual_assignments(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    set_plugins_only(&mut g, true)?;
    fs::write(
        g.root.join("first.lua"),
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.name == "2.jpg" then return {"person::First", "theme::Ordered"} end
    if media.name == "10.jpg" then return {"album::PluginAlbum"} end
    if media.name == "fresh.jpg" then return {"theme::Fresh"} end
    return {}
end}
"#,
    )?;
    fs::write(
        g.root.join("second.lua"),
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.name == "2.jpg" then
        for _, tag in ipairs(media.tags) do
            if tag == "theme::Ordered" then
                return {"person::Second", "rank::FromPlugin"}
            end
        end
    end
    if media.name == "clip.mp4" then return {"theme::Video"} end
    return {}
end}
"#,
    )?;
    install_plugin_config(&mut g, &["first.lua", "second.lua"])?;
    g.first_scan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM media")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(count, 4);

    assert_eq!(
        assignment_names(&g, "2.jpg", "person").await?,
        ["First", "Second"]
    );
    assert_eq!(assignment_names(&g, "2.jpg", "theme").await?, ["Ordered"]);
    assert_eq!(assignment_names(&g, "2.jpg", "rank").await?, ["FromPlugin"]);
    assert!(assignment_names(&g, "2.jpg", "album").await?.is_empty());
    assert_eq!(
        assignment_names(&g, "10.jpg", "album").await?,
        ["PluginAlbum"]
    );
    assert!(assignment_names(&g, "10.jpg", "person").await?.is_empty());
    assert_eq!(assignment_names(&g, "clip.mp4", "theme").await?, ["Video"]);
    assert!(assignment_names(&g, "clip.mp4", "person").await?.is_empty());
    assert!(
        assignment_names(&g, "50%_off.jpg", "person")
            .await?
            .is_empty()
    );
    assert!(
        assignment_names(&g, "50%_off.jpg", "theme")
            .await?
            .is_empty()
    );
    let empty = g.id("50%_off.jpg").await?;
    let labels = g.get(&format!("/api/asset/{empty}/label")).await?;
    assert!(labels["inferred_person"].is_null());
    assert!(labels["tags"].as_array().expect("tags").is_empty());
    for (namespace, name) in [("person", "Ada"), ("person", "Sam"), ("album", "Trip")] {
        assert_eq!(
            tag_id(&g, namespace, name).await?,
            None,
            "{namespace}::{name}"
        );
    }
    assert!(album_source_paths(&g, "Trip").await?.is_empty());

    let media = g.id("2.jpg").await?;
    let manual_person = catalog::create_person(&g.state, "Manual Person").await?.id;
    let manual_tag = catalog::create_tag(&g.state, "theme", "Manual").await?.id;
    assert_eq!(
        g.post(
            &format!("/api/asset/{media}/label"),
            json!({"person_id":manual_person,"tag_id":manual_tag})
        )
        .await?
        .status(),
        200
    );
    assert_eq!(
        g.post(
            &format!("/api/asset/{media}/label"),
            json!({"tag":"album::Manual Album"})
        )
        .await?
        .status(),
        200
    );
    let source = g.state.settings.source.clone();
    fs::write(source.join("Ada/Trip/fresh.jpg"), b"fresh photo")?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    assert_eq!(
        assignment_names(&g, "2.jpg", "person").await?,
        ["First", "Manual Person", "Second"]
    );
    assert_eq!(
        assignment_names(&g, "2.jpg", "theme").await?,
        ["Manual", "Ordered"]
    );
    assert_eq!(
        assignment_names(&g, "2.jpg", "album").await?,
        ["Manual Album"]
    );
    assert_eq!(assignment_names(&g, "fresh.jpg", "theme").await?, ["Fresh"]);
    assert!(
        assignment_names(&g, "fresh.jpg", "person")
            .await?
            .is_empty()
    );
    assert!(assignment_names(&g, "fresh.jpg", "album").await?.is_empty());
    Ok(())
}

#[derive(Clone, Default)]
struct CapturedLogs(Arc<std::sync::Mutex<Vec<u8>>>);

impl CapturedLogs {
    fn contents(&self) -> String {
        String::from_utf8(self.0.lock().expect("captured logs").clone()).expect("utf-8 logs")
    }
}

impl std::io::Write for CapturedLogs {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .expect("captured logs")
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[sqlx::test]
async fn indexer_logs_tick_failures_and_keeps_running(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    g.state.db.close().await;
    let logs = CapturedLogs::default();
    let writer = logs.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let result =
        tokio::time::timeout(Duration::from_millis(100), super::run(g.state.clone())).await;
    assert!(result.is_err(), "indexer loop should outlive a failed tick");
    let output = logs.contents();
    assert!(output.contains("ERROR"), "{output}");
    assert!(output.contains("Indexer"), "{output}");
    Ok(())
}

#[sqlx::test]
async fn tick_skips_when_the_scan_advisory_lock_is_held(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let id = queue(&g.state.db).await?;
    let mut holder = g.state.db.acquire().await?;
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(SCAN_LOCK)
        .execute(&mut *holder)
        .await?;
    tick(&g.state).await?;
    let state: String = sqlx::query_scalar("SELECT state FROM scans WHERE id=$1")
        .bind(id)
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(state, "queued");
    sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(SCAN_LOCK)
        .execute(&mut *holder)
        .await?;
    Ok(())
}

#[sqlx::test]
async fn elapsed_interval_queues_and_runs_a_new_scan(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .scan_interval = Duration::from_secs(1);
    let before: (i64, i64) = sqlx::query_as("SELECT count(*), COALESCE(max(id),0) FROM scans")
        .fetch_one(&g.state.db)
        .await?;
    sqlx::query("UPDATE scans SET finished_at=now()-interval '10 seconds'")
        .execute(&g.state.db)
        .await?;
    tick(&g.state).await?;
    let (id, state, files): (i64, String, i64) =
        sqlx::query_as("SELECT id,state,files FROM scans ORDER BY id DESC LIMIT 1")
            .fetch_one(&g.state.db)
            .await?;
    let after: (i64, i64) = sqlx::query_as("SELECT count(*), COALESCE(max(id),0) FROM scans")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(after, (before.0 + 1, id));
    assert!(id > before.1);
    assert_eq!(state, "done");
    assert!(files > 0);
    Ok(())
}

#[sqlx::test]
async fn unreadable_entry_helpers_record_skips(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let scan: Option<i64> = sqlx::query_scalar("SELECT max(id) FROM scans")
        .fetch_one(&g.state.db)
        .await?;
    let scan = scan.expect("scan row");
    let mut connection = g.state.db.acquire().await?;
    let io_error = || std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied");
    assert!(
        read_directory(&mut connection, scan, "helper-dir", Err(io_error()))
            .await?
            .is_none()
    );
    assert!(
        next_directory_entry(&mut connection, scan, "helper-dir", Err(io_error()))
            .await?
            .is_none()
    );
    assert!(
        checked_entry::<u8>(&mut connection, scan, "helper-dir/a.jpg", Err(io_error()))
            .await?
            .is_none()
    );
    let skipped: Vec<String> =
        sqlx::query_scalar("SELECT path FROM scan_skips WHERE scan_id=$1 ORDER BY path")
            .bind(scan)
            .fetch_all(&g.state.db)
            .await?;
    assert_eq!(skipped, ["helper-dir", "helper-dir/a.jpg"]);
    Ok(())
}

async fn schema_has_relation(
    connection: &mut sqlx::PgConnection,
    schema: &str,
    name: &str,
) -> sqlx::Result<bool> {
    let oid: Option<i64> = sqlx::query_scalar(
        "SELECT c.oid::bigint FROM pg_class c
         JOIN pg_namespace n ON n.oid=c.relnamespace
         WHERE n.nspname=$1 AND c.relname=$2",
    )
    .bind(schema)
    .bind(name)
    .fetch_optional(connection)
    .await?;
    Ok(oid.is_some())
}

#[sqlx::test]
async fn prepare_rebuild_reuses_an_existing_staging_schema(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let mut connection = g.state.db.acquire().await?;
    let scan = 424_242i64;
    let schema = format!("rebuild_catalog_{scan}");
    sqlx::query(&format!("CREATE SCHEMA {schema}"))
        .execute(&mut *connection)
        .await?;
    sqlx::query(&format!("CREATE TABLE {schema}.sentinel (id int)"))
        .execute(&mut *connection)
        .await?;
    assert_eq!(prepare_rebuild(&mut connection, scan).await?, schema);
    assert!(schema_has_relation(&mut connection, &schema, "sentinel").await?);
    assert!(!schema_has_relation(&mut connection, &schema, "media").await?);
    let search_path: String = sqlx::query_scalar("SHOW search_path")
        .fetch_one(&mut *connection)
        .await?;
    assert!(search_path.contains(&schema), "{search_path}");
    sqlx::query("SET search_path TO public")
        .execute(&mut *connection)
        .await?;
    sqlx::query(&format!("DROP SCHEMA {schema} CASCADE"))
        .execute(&mut *connection)
        .await?;
    Ok(())
}

#[sqlx::test]
async fn directory_classification_resolves_people_sites_and_albums_once(db: PgPool) -> Result<()> {
    use super::plugin::Tag;

    let g = Gallery::new(db).await?;
    let mut connection = g.state.db.acquire().await?;
    let mut root = DirectoryClassification::new(Folder::from_path("", false));
    assert_eq!(root.ensure_person(&mut connection).await?, None);
    assert_eq!(root.ensure_person(&mut connection).await?, None);
    assert_eq!(root.ensure_album(&mut connection, None, None).await?, None);
    let mut raw_root = DirectoryClassification {
        folder: Folder {
            person: None,
            album: None,
        },
        person: None,
        albums: Default::default(),
        sites: Default::default(),
    };
    assert_eq!(raw_root.ensure_person(&mut connection).await?, None);

    let mut person = DirectoryClassification::new(Folder::from_path("Cache Person", false));
    let first = person
        .ensure_person(&mut connection)
        .await?
        .expect("person created");
    let people: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM tags WHERE namespace='person' AND tag_key='name:cache person'",
    )
    .fetch_all(&mut *connection)
    .await?;
    assert_eq!(people, [first]);
    assert_eq!(person.ensure_person(&mut connection).await?, Some(first));
    let people: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM tags WHERE namespace='person' AND tag_key='name:cache person'",
    )
    .fetch_all(&mut *connection)
    .await?;
    assert_eq!(people, [first]);

    let mut classified =
        DirectoryClassification::new(Folder::from_path("Cache Person/Trip", false));
    assert_eq!(
        classified.ensure_person(&mut connection).await?,
        Some(first)
    );
    let album = classified
        .ensure_album(&mut connection, Some(first), None)
        .await?
        .expect("album created");
    let albums: Vec<(i64, String, Option<i64>)> = sqlx::query_as(
        "SELECT id,name,source_person_id FROM tags
         WHERE namespace='album' AND source_path='Cache Person/Trip'",
    )
    .fetch_all(&mut *connection)
    .await?;
    assert_eq!(albums, [(album, "Trip".to_owned(), Some(first))]);
    assert_eq!(
        classified
            .ensure_album(&mut connection, Some(first), None)
            .await?,
        Some(album)
    );
    let albums: Vec<(i64, String, Option<i64>)> = sqlx::query_as(
        "SELECT id,name,source_person_id FROM tags
         WHERE namespace='album' AND source_path='Cache Person/Trip'",
    )
    .fetch_all(&mut *connection)
    .await?;
    assert_eq!(albums, [(album, "Trip".to_owned(), Some(first))]);

    let tag = Tag {
        namespace: "site".into(),
        name: "Cache Site".into(),
        key: "name:cache site".into(),
        image: None,
        description: None,
        plugin_priority: 0,
    };
    let site = person.ensure_site(&mut connection, &tag).await?;
    let sites: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM tags WHERE namespace='site' AND tag_key='name:cache site'",
    )
    .fetch_all(&mut *connection)
    .await?;
    assert_eq!(sites, [site]);
    assert_eq!(person.ensure_site(&mut connection, &tag).await?, site);
    let sites: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM tags WHERE namespace='site' AND tag_key='name:cache site'",
    )
    .fetch_all(&mut *connection)
    .await?;
    assert_eq!(sites, [site]);
    Ok(())
}

#[sqlx::test]
async fn pre_epoch_file_timestamps_are_recorded_as_negative_nanoseconds(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let path = g.state.settings.source.join("Ada/Trip/old.jpg");
    fs::write(&path, b"old photo")?;
    fs::File::options().write(true).open(&path)?.set_times(
        fs::FileTimes::new()
            .set_modified(std::time::SystemTime::UNIX_EPOCH - Duration::from_secs(60)),
    )?;
    let modified_time = fs::metadata(&path)?.modified()?;
    let before_epoch = std::time::UNIX_EPOCH
        .duration_since(modified_time)
        .expect("pre-epoch timestamp");
    g.rescan().await?;
    let modified: i64 =
        sqlx::query_scalar("SELECT modified_ns FROM media WHERE path='Ada/Trip/old.jpg'")
            .fetch_one(&g.state.db)
            .await?;
    assert_eq!(modified, -i64::try_from(before_epoch.as_nanos())?);
    assert!(modified < 0);
    Ok(())
}

#[sqlx::test]
async fn active_scan_detection_skips_a_fresh_interval(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    sqlx::query("UPDATE scans SET finished_at=now()")
        .execute(&g.state.db)
        .await?;
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .scan_interval = Duration::from_secs(3600);
    let before: (i64, i64) = sqlx::query_as("SELECT count(*), COALESCE(max(id),0) FROM scans")
        .fetch_one(&g.state.db)
        .await?;
    let mut connection = g.state.db.acquire().await?;
    run_scan_if_active(&g.state, &mut connection).await?;
    let after: (i64, i64) = sqlx::query_as("SELECT count(*), COALESCE(max(id),0) FROM scans")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(after, before);
    let active: i64 =
        sqlx::query_scalar("SELECT count(*) FROM scans WHERE state IN ('queued','running')")
            .fetch_one(&g.state.db)
            .await?;
    assert_eq!(active, 0);
    Ok(())
}
