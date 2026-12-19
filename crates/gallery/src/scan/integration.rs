use super::{queue, tick};
use crate::{Settings, State, catalog, http, tag_media};
use anyhow::Result;
use axum::{
    body::{Body, to_bytes},
    http::Request,
    response::Response,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::{fs, path::PathBuf, sync::Arc, time::Duration};
use tower::ServiceExt;

pub(crate) struct Gallery {
    root: PathBuf,
    pub(crate) state: State,
    cookie: String,
}

impl Drop for Gallery {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Gallery {
    pub(crate) async fn new(db: PgPool) -> Result<Self> {
        let root = std::env::temp_dir().join(format!("lichtwerk-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root)?;
        let state = State {
            db,
            settings: Arc::new(Settings {
                source: root.join("source"),
                source_id: "fixture".into(),
                cache: root.join("cache"),
                cache_bytes: 1024 * 1024,
                web: root.join("web"),
                password: Sha256::digest(b"test-password").into(),
                secure_cookie: true,
                scan_interval: Duration::ZERO,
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
        fs::write(source.join(".gallery-source-id"), "fixture\n")?;
        for file in [
            "Ada/Trip/10.jpg",
            "Ada/Trip/2.jpg",
            "Ada/clip.mp4",
            "Sam/Trip/50%_off.jpg",
            "ignored.jpg",
            "Ada/notes.txt",
        ] {
            fs::write(source.join(file), b"0123456789")?;
        }
        gallery.rescan().await?;
        let login = gallery
            .post("/api/login", json!({"password":"test-password"}))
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

    async fn rescan(&self) -> Result<()> {
        queue(&self.state).await?;
        tick(&self.state).await
    }

    async fn request(&self, request: Request<Body>) -> Result<Response> {
        Ok(http::router(self.state.clone()).oneshot(request).await?)
    }

    async fn post(&self, path: &str, data: Value) -> Result<Response> {
        self.request(
            Request::post(path)
                .header("cookie", &self.cookie)
                .header("x-gallery-request", "1")
                .header("content-type", "application/json")
                .body(Body::from(data.to_string()))?,
        )
        .await
    }

    async fn get(&self, path: &str) -> Result<Value> {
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

    async fn album(&self) -> Result<i64> {
        Ok(
            sqlx::query_scalar("SELECT id FROM tags WHERE source_path='Ada/Trip'")
                .fetch_one(&self.state.db)
                .await?,
        )
    }
}

async fn decode(response: Response) -> Result<Value> {
    Ok(serde_json::from_slice(
        &to_bytes(response.into_body(), 1024 * 1024).await?,
    )?)
}

#[sqlx::test]
async fn imports_only_media_under_people(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let page = g.get("/api/media").await?;
    assert_eq!(page["items"].as_array().expect("items").len(), 4);
    let videos = g.get("/api/media?kind=video").await?;
    assert_eq!(videos["items"][0]["name"], "clip.mp4");
    assert!(videos["items"][0]["album_id"].is_null());
    Ok(())
}

#[sqlx::test]
async fn same_named_albums_keep_separate_memberships(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let albums = g.get("/api/albums").await?;
    let items = albums["items"].as_array().expect("albums");
    assert_eq!(items.len(), 2);
    assert_ne!(items[0]["id"], items[1]["id"]);
    assert_ne!(items[0]["source_path"], items[1]["source_path"]);
    Ok(())
}

#[sqlx::test]
async fn album_cursor_follows_numeric_order(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let path = format!("/api/media?album={}&limit=1", g.album().await?);
    let first = g.get(&path).await?;
    assert_eq!(first["items"][0]["name"], "2.jpg");
    let last = g.get(&format!("{path}&before={}", first["next"])).await?;
    assert_eq!(last["items"][0]["name"], "10.jpg");
    assert_eq!(last["next"], Value::Null);
    Ok(())
}

#[sqlx::test]
async fn manual_order_and_reset_restore_album_sequence(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let album = g.album().await?;
    let id = g.id("10.jpg").await?;
    tag_media::move_item(&g.state, album, id, -1).await?;
    let path = format!("/api/media?gallery={album}&limit=1");
    assert_eq!(g.get(&path).await?["items"][0]["id"], id);
    assert_eq!(
        g.get(&format!("{path}&before={id}")).await?["items"][0]["name"],
        "2.jpg"
    );
    tag_media::reset_order(&g.state, album).await?;
    assert_eq!(g.get(&path).await?["items"][0]["name"], "2.jpg");
    Ok(())
}

#[sqlx::test]
async fn search_escapes_sql_wildcards(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    for q in ["%25", "_", "OFF"] {
        let page = g.get(&format!("/api/media?q={q}")).await?;
        assert_eq!(page["items"].as_array().expect("results").len(), 1);
        assert_eq!(page["items"][0]["name"], "50%_off.jpg");
    }
    Ok(())
}

#[sqlx::test]
async fn retrying_duplicate_batch_is_idempotent(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let id = g.id("2.jpg").await?;
    for changed in [2, 0] {
        let response = g
            .post(
                "/api/media/labels",
                json!({"media_ids":[id,id,g.id("10.jpg").await?],"new_tag":"theme::Sky"}),
            )
            .await?;
        assert_eq!(decode(response).await?["changed"], changed);
    }
    Ok(())
}

#[sqlx::test]
async fn missing_media_rolls_back_whole_batch(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let id = g.id("2.jpg").await?;
    let tag = catalog::create_tag(&g.state, "", "Blue").await?.id;
    assert!(
        catalog::bulk_label(&g.state, &[id, -1], vec![tag], Some(("", "Green")), false)
            .await
            .is_err()
    );
    let count:i64=sqlx::query_scalar("SELECT count(*) FROM tags WHERE name='Green' OR id IN (SELECT tag_id FROM media_tags WHERE tag_id=$1)").bind(tag).fetch_one(&g.state.db).await?;
    assert_eq!(count, 0);
    Ok(())
}

#[sqlx::test]
async fn bulk_removal_preserves_imported_album(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let id = g.id("2.jpg").await?;
    let album = g.album().await?;
    let tag = catalog::create_tag(&g.state, "", "Blue").await?.id;
    catalog::bulk_label(&g.state, &[id], vec![tag], None, false).await?;
    assert_eq!(
        catalog::bulk_label(&g.state, &[id], vec![tag, album], None, true).await?,
        1
    );
    assert_eq!(
        g.get(&format!("/api/media?album={album}")).await?["items"][0]["id"],
        id
    );
    Ok(())
}

#[sqlx::test]
async fn combined_tags_match_only_intersection(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let id = g.id("2.jpg").await?;
    let tag = catalog::create_tag(&g.state, "", "Blue").await?.id;
    catalog::bulk_label(
        &g.state,
        &[id, g.id("clip.mp4").await?],
        vec![tag],
        None,
        false,
    )
    .await?;
    let page = g
        .get(&format!("/api/media?tags={tag},{}", g.album().await?))
        .await?;
    assert_eq!(page["items"].as_array().expect("items").len(), 1);
    assert_eq!(page["items"][0]["id"], id);
    Ok(())
}

#[sqlx::test]
async fn failed_scan_retains_catalog_until_source_recovers(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let source = &g.state.settings.source;
    fs::remove_file(source.join("Ada/clip.mp4"))?;
    fs::write(source.join(".gallery-source-id"), "another-nas")?;
    g.rescan().await?;
    assert_eq!(
        g.get("/api/media?kind=video").await?["items"][0]["name"],
        "clip.mp4"
    );
    fs::write(source.join(".gallery-source-id"), "fixture")?;
    g.rescan().await?;
    assert_eq!(g.get("/api/media?kind=video").await?["items"], json!([]));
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
    let (a, b) = tokio::try_join!(queue(&g.state), queue(&g.state))?;
    assert_eq!(a, b);
    tick(&g.state).await?;
    assert_ne!(queue(&g.state).await?, a);
    Ok(())
}

#[sqlx::test]
async fn paths_cannot_escape_source(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    for path in ["../outside", "/etc/passwd", "Ada/../Sam"] {
        assert!(super::safe_path(&g.state, path).await.is_err());
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&g.root, g.state.settings.source.join("link"))?;
        assert!(super::safe_path(&g.state, "link/source").await.is_err());
    }
    Ok(())
}

#[sqlx::test]
async fn video_byte_ranges_include_only_requested_bytes(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let path = format!("/api/original/{}", g.id("clip.mp4").await?);
    for (range, expected) in [
        ("bytes=2-5", "2345"),
        ("bytes=-3", "789"),
        ("bytes=8-", "89"),
    ] {
        let response = g
            .request(
                Request::get(&path)
                    .header("cookie", &g.cookie)
                    .header("range", range)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), 206);
        assert_eq!(to_bytes(response.into_body(), 32).await?, expected);
    }
    Ok(())
}

#[sqlx::test]
async fn unsatisfiable_range_returns_file_size(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let path = format!("/api/original/{}", g.id("clip.mp4").await?);
    let response = g
        .request(
            Request::get(path)
                .header("cookie", &g.cookie)
                .header("range", "bytes=100-")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), 416);
    assert_eq!(response.headers()["content-range"], "bytes */10");
    Ok(())
}

#[sqlx::test]
async fn logout_revokes_existing_cookie(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    assert_eq!(g.get("/api/session").await?["authenticated"], true);
    assert!(
        g.post("/api/logout", json!({}))
            .await?
            .status()
            .is_success()
    );
    let response = g
        .request(
            Request::get("/api/media")
                .header("cookie", &g.cookie)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), 401);
    Ok(())
}

#[sqlx::test]
async fn writes_require_gallery_header_even_with_cookie(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let response = g
        .request(
            Request::post("/api/scan")
                .header("cookie", &g.cookie)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), 403);
    Ok(())
}

#[sqlx::test]
async fn unauthenticated_original_is_private(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let response = g
        .request(
            Request::get(format!("/api/original/{}", g.id("clip.mp4").await?))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), 401);
    assert_eq!(response.headers()["cache-control"], "private, no-store");
    Ok(())
}

#[sqlx::test]
async fn invalid_bulk_requests_are_rejected(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    for payload in [
        json!({"media_ids":[],"new_tag":"a"}),
        json!({"media_ids":[1],"new_tag":"a","remove":true}),
        json!({"media_ids":[1],"new_tag":"person::"}),
        json!({"media_ids":(1..=10001).collect::<Vec<_>>(),"new_tag":"a"}),
    ] {
        assert_eq!(g.post("/api/media/labels", payload).await?.status(), 400);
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
async fn cover_rejects_out_of_bounds_crop_and_supports_reset(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let album = g.album().await?;
    let path = format!("/api/tags/{album}/cover");
    for (crop, status) in [
        ("0,0,0,10", 400),
        ("900,0,101,50", 400),
        ("900,0,100,1000", 200),
    ] {
        let response = g
            .request(
                Request::post(format!("{path}?crop=%5B{crop}%5D"))
                    .header("cookie", &g.cookie)
                    .header("x-gallery-request", "1")
                    .body(Body::from(vec![255, 216, 255, 255, 217]))?,
            )
            .await?;
        assert_eq!(response.status(), status);
    }
    assert!(tag_media::stored_cover(&g.state, album).await?.is_some());
    assert!(
        g.post(&format!("{path}/reset"), json!({}))
            .await?
            .status()
            .is_success()
    );
    assert!(tag_media::stored_cover(&g.state, album).await?.is_none());
    Ok(())
}

#[sqlx::test]
async fn descriptions_are_trimmed_and_clearable(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let path = format!("/api/tags/{}", g.album().await?);
    for (text, expected) in [("  Trip  ", json!("Trip")), ("   ", Value::Null)] {
        assert_eq!(
            g.post(&path, json!({"description":text})).await?.status(),
            200
        );
        assert_eq!(g.get(&path).await?["description"], expected);
    }
    assert_eq!(
        g.post(&path, json!({"description":"x".repeat(4001)}))
            .await?
            .status(),
        400
    );
    Ok(())
}

#[sqlx::test]
async fn preview_requests_reuse_jobs_and_cached_bytes(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let id = g.id("2.jpg").await?;
    let path = format!("/api/preview/{id}/1/grid");
    for status in [202, 202, 200] {
        if status == 200 {
            let cache = crate::media::preview_path(&g.state, id, 1, "grid");
            fs::create_dir_all(cache.parent().expect("cache directory"))?;
            fs::write(cache, b"preview")?;
        }
        let response = g
            .request(
                Request::get(&path)
                    .header("cookie", &g.cookie)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), status);
        if status == 200 {
            assert_eq!(to_bytes(response.into_body(), 32).await?, "preview");
        }
    }
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM previews WHERE media_id=$1 AND variant='grid'")
            .bind(id)
            .fetch_one(&g.state.db)
            .await?;
    assert_eq!(count, 1);
    Ok(())
}
