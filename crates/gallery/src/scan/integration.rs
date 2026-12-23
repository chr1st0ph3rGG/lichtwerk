use super::{queue, tick};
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
    assert_eq!(labels["inferred_person"]["name"], "Ada");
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
async fn lua_imports_only_new_paths_and_retries_previously_skipped_files(db: PgPool) -> Result<()> {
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
    let source = &g.state.settings.source;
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
    assert_eq!(count, 6);
    assert_eq!(g.id("clip.mp4").await?, video);
    assert_eq!(
        g.get(&format!("/api/media?tags={manual}")).await?["items"][0]["id"],
        video
    );
    let new_people: i64 =
        sqlx::query_scalar("SELECT count(*) FROM tags WHERE namespace='person' AND name='New'")
            .fetch_one(&g.state.db)
            .await?;
    assert_eq!(new_people, 0);

    fs::write(
        g.root.join("first.lua"),
        "return {api_version=1,tags_for_media=function() return {'rank::Accepted'} end}",
    )?;
    fs::write(
        g.root.join("second.lua"),
        "return {api_version=1,tags_for_media=function() return {} end}",
    )?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    let accepted = g.get("/api/options?q=rank%3A%3AAccepted").await?["tags"][0]["id"]
        .as_i64()
        .expect("tag ID");
    let accepted_media = g.get(&format!("/api/media?tags={accepted}")).await?;
    assert_eq!(accepted_media["items"].as_array().expect("items").len(), 1);
    assert_eq!(accepted_media["items"][0]["name"], "01.jpg");
    for (tag, file) in [("First", "first.jpg"), ("Second", "second.jpg")] {
        let id = g.get(&format!("/api/options?q=rank%3A%3A{tag}")).await?["tags"][0]["id"]
            .as_i64()
            .expect("tag ID");
        assert_eq!(
            g.get(&format!("/api/media?tags={id}")).await?["items"][0]["name"],
            file
        );
    }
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
    let mut g = Gallery::new(db).await?;
    fs::write(g.root.join("outside.txt"), "outside the media library")?;
    std::os::unix::fs::symlink(
        g.root.join("outside.txt"),
        g.state.settings.source.join("escape-file"),
    )?;
    std::os::unix::fs::symlink(&g.root, g.state.settings.source.join("escape-dir"))?;
    fs::write(g.state.settings.source.join("new.jpg"), b"new photo")?;
    for (operation, message) in [
        (r#"gallery.fs.read("../outside.txt")"#, "relative"),
        (r#"gallery.fs.stat("/outside.txt")"#, "relative"),
        (r#"gallery.fs.read("escape-file")"#, "regular file"),
        (r#"gallery.fs.list("escape-dir")"#, "directory"),
        (r#"gallery.fs.stat("escape-dir/outside.txt")"#, "directory"),
        (r#"gallery.fs.read(".", 1)"#, "regular file"),
        (r#"gallery.fs.read("Ada/Trip/2.jpg", 1048577)"#, "1 MiB"),
        (
            r#"for i=1,33 do gallery.fs.stat(".") end"#,
            "filesystem call limit",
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
    assert_eq!(labels["inferred_person"]["description"], "Person biography");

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
