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
        let gallery = Self::unconfigured(db).await?;
        assert_eq!(gallery.post("/api/setup", json!({})).await?.status(), 200);
        tick(&gallery.state).await?;
        Ok(gallery)
    }

    async fn unconfigured(db: PgPool) -> Result<Self> {
        let root = std::env::temp_dir().join(format!("lichtwerk-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root)?;
        let state = State {
            db,
            mounts: Default::default(),
            settings: Arc::new(Settings {
                source: root.join("source"),
                mountinfo: None,
                cache: root.join("cache"),
                cache_bytes: 1024 * 1024,
                web: root.join("web"),
                password: Some(Sha256::digest(b"test-password").into()),
                secure_cookie: true,
                scan_interval: Duration::ZERO,
                tag_script: None,
                scan_plugins_config: None,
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
        queue(&self.state.db).await?;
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
async fn flat_library_works_without_a_person_tag(db: PgPool) -> Result<()> {
    let g = Gallery::unconfigured(db).await?;
    let source = &g.state.settings.source;
    fs::remove_dir_all(source.join("Ada"))?;
    fs::remove_dir_all(source.join("Sam"))?;
    fs::write(source.join("Still.jpg"), b"still")?;
    fs::write(source.join("Clip.mp4"), b"clip")?;
    assert_eq!(g.post("/api/setup", json!({})).await?.status(), 200);
    tick(&g.state).await?;

    assert_eq!(g.get("/api/tags?scope=person").await?["items"], json!([]));
    let photos = g.get("/api/media?kind=image").await?;
    let image_id = photos["items"][0]["id"].as_i64().expect("photo ID");
    assert_eq!(photos["items"][0]["name"], "Still.jpg");
    assert!(photos["items"][0]["person_id"].is_null());
    let albums = g.get("/api/albums").await?;
    assert_eq!(albums["items"][0]["video"]["name"], "Clip.mp4");
    assert!(albums["items"][0]["video"]["person_id"].is_null());

    let label = format!("/api/asset/{image_id}/label");
    let assignments = g.get(&label).await?;
    assert!(assignments["inferred_person"].is_null());
    assert_eq!(assignments["people"], json!([]));
    let person = catalog::create_person(&g.state, "Ada").await?.id;
    assert_eq!(
        g.post(&label, json!({"person_id":person})).await?.status(),
        200
    );
    assert_eq!(
        g.get(&format!("/api/media?person={person}")).await?["items"][0]["id"],
        image_id
    );

    g.rescan().await?;
    assert_eq!(g.get(&label).await?["people"][0]["id"], person);
    assert_eq!(
        g.post(&label, json!({"person_id":person,"remove":true}))
            .await?
            .status(),
        200
    );
    assert_eq!(
        g.get(&format!("/api/media?person={person}")).await?["items"],
        json!([])
    );
    let response = g
        .request(
            Request::get(format!("/api/original/{image_id}"))
                .header("cookie", &g.cookie)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(to_bytes(response.into_body(), 32).await?, "still");
    Ok(())
}

#[sqlx::test]
async fn same_named_albums_keep_separate_memberships(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let albums = g.get("/api/albums").await?;
    let items: Vec<_> = albums["items"]
        .as_array()
        .expect("albums")
        .iter()
        .filter(|album| album["video"].is_null())
        .collect();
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
    let cursor = first["next"].as_str().expect("media cursor");
    let last = g.get(&format!("{path}&before={cursor}")).await?;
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
    let before = catalog::Cursor::Media(id).encode();
    assert_eq!(
        g.get(&format!("{path}&before={before}")).await?["items"][0]["name"],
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
async fn people_directory_paginates_beyond_the_options_limit_and_searches_all_names(
    db: PgPool,
) -> Result<()> {
    let g = Gallery::new(db).await?;
    sqlx::query(
        "INSERT INTO tags(namespace,name,tag_key)
         SELECT 'person','P' || lpad(i::text,3,'0'),'fixture:' || i FROM generate_series(1,105) i",
    )
    .execute(&g.state.db)
    .await?;
    let first = g.get("/api/tags?scope=person&limit=100").await?;
    let first_items = first["items"].as_array().expect("first page");
    assert_eq!(first_items.len(), 100);
    assert_eq!(first_items[0]["name"], "Ada");
    assert_eq!(first_items[99]["name"], "P099");
    let cursor = first["next"].as_str().expect("cursor");
    let remaining = g
        .get(&format!("/api/tags?scope=person&limit=100&before={cursor}"))
        .await?;
    assert_eq!(remaining["items"].as_array().expect("second page").len(), 7);
    assert_eq!(remaining["items"][0]["name"], "P100");
    assert_eq!(remaining["items"][6]["name"], "Sam");
    assert!(remaining["next"].is_null());
    let search = g.get("/api/tags?q=person%3A%3Ap105").await?;
    assert_eq!(search["items"].as_array().expect("search page").len(), 1);
    assert_eq!(search["items"][0]["name"], "P105");
    let albums = g.get("/api/tags?scope=album&q=album%3A%3Atrip").await?;
    assert_eq!(albums["items"].as_array().expect("albums").len(), 2);
    let general = g.get("/api/tags?scope=general&q=trip").await?;
    assert_eq!(general["items"], json!([]));
    let filtered = g.get("/api/tags?scope=person&initial=p&q=p105").await?;
    assert_eq!(filtered["items"][0]["name"], "P105");
    let wrong_initial = g.get("/api/tags?scope=person&initial=a&q=p105").await?;
    assert_eq!(wrong_initial["items"], json!([]));
    catalog::create_person(&g.state, "2K").await?;
    let other = g.get("/api/tags?scope=person&initial=%23").await?;
    assert_eq!(other["items"][0]["name"], "2K");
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

#[sqlx::test]
async fn people_and_namespaced_tags_are_searchable(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    assert_eq!(
        g.post("/api/people", json!({"name":"   "})).await?.status(),
        400
    );
    let response = g
        .post("/api/people", json!({"name":"  New Person "}))
        .await?;
    assert_eq!(response.status(), 200);
    assert_eq!(decode(response).await?["name"], "New Person");
    let response = g
        .post("/api/tags", json!({"name":"Theme::Outside"}))
        .await?;
    assert_eq!(response.status(), 200);
    assert_eq!(decode(response).await?["namespace"], "theme");
    assert_eq!(
        g.post("/api/tags", json!({"name":"theme::"}))
            .await?
            .status(),
        400
    );
    let options = g.get("/api/options?q=theme%3A%3Aout").await?;
    assert_eq!(options["people"], json!([]));
    assert_eq!(options["albums"], json!([]));
    assert_eq!(options["tags"][0]["name"], "Outside");
    Ok(())
}

#[sqlx::test]
async fn labels_on_albums_and_assets_are_independent(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let album = g.album().await?;
    let asset = g.id("2.jpg").await?;
    let sam = catalog::create_person(&g.state, "Sam").await?.id;
    let album_url = format!("/api/album/{album}/label");
    let asset_url = format!("/api/asset/{asset}/label");
    let response = g
        .post(&album_url, json!({"person_id":sam,"tag":"theme::Trip"}))
        .await?;
    assert_eq!(response.status(), 200);
    let labels = decode(response).await?;
    assert_eq!(labels["people"][0]["id"], sam);
    assert_eq!(labels["inferred_person"]["name"], "Ada");
    let tag = labels["tags"][0]["id"].as_i64().expect("tag ID");
    assert_eq!(g.get(&asset_url).await?["people"], json!([]));
    assert_eq!(
        g.get(&format!("/api/albums?person={sam}&tags={tag}"))
            .await?["items"][0]["id"],
        album
    );
    assert_eq!(
        g.post(&asset_url, json!({"tag_id":tag})).await?.status(),
        200
    );
    assert_eq!(
        g.post(
            &album_url,
            json!({"person_id":sam,"tag_id":tag,"remove":true})
        )
        .await?
        .status(),
        200
    );
    assert_eq!(g.get(&album_url).await?["tags"], json!([]));
    assert_eq!(
        g.get(&asset_url).await?["tags"]
            .as_array()
            .expect("labels")
            .len(),
        2
    );
    assert_eq!(
        g.post(&asset_url, json!({"tag":"theme::"})).await?.status(),
        400
    );
    assert_eq!(
        g.post(&asset_url, json!({"person_id":tag})).await?.status(),
        404
    );
    assert_eq!(
        g.post(&asset_url, json!({"tag_id":-1})).await?.status(),
        400
    );
    Ok(())
}

#[sqlx::test]
async fn standalone_videos_and_album_counts_use_the_catalog_memberships(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    fs::write(g.state.settings.source.join("Ada/Trip/3.mp4"), b"fixture")?;
    g.rescan().await?;

    let ada = g.get("/api/tags?scope=person&q=Ada").await?;
    let person = &ada["items"][0];
    assert_eq!(person["album_count"], 1);
    assert_eq!(person["video_count"], 2);
    assert_eq!(person["image_count"], 2);

    let album = g.album().await?;
    let person_id = person["id"].as_i64().expect("person ID");
    let path = format!("/api/albums?person={person_id}&limit=1");
    let first = g.get(&path).await?;
    assert_eq!(first["items"][0]["id"], album);
    assert_eq!(first["items"][0]["media_count"], 2);
    let photos = g.get(&format!("/api/media?gallery={album}")).await?;
    assert_eq!(photos["items"].as_array().expect("photos").len(), 2);
    assert!(
        photos["items"]
            .as_array()
            .expect("photos")
            .iter()
            .all(|asset| asset["kind"] == "image")
    );
    assert_eq!(
        g.get(&format!("/api/media?gallery={album}&kind=video"))
            .await?["items"],
        json!([])
    );
    let photo = g.id("10.jpg").await?;
    let result = g
        .post(
            &format!("/api/tags/{album}/order"),
            json!({"media_id":photo,"direction":-1}),
        )
        .await?;
    assert_eq!(result.status(), 200);
    assert_eq!(
        g.get(&format!("/api/media?gallery={album}")).await?["items"][0]["id"],
        photo
    );
    let album_cursor = first["next"].as_str().expect("album cursor");
    let videos = g.get(&format!("{path}&before={album_cursor}")).await?;
    assert_eq!(videos["items"][0]["media_count"], 1);
    let video = g.id("3.mp4").await?;
    assert_eq!(videos["items"][0]["video"]["id"], video);
    // Video cards carry the positive media id; only the cursor kind marks them.
    assert_eq!(videos["items"][0]["id"], video);
    let video_cursor = videos["next"].as_str().expect("video cursor");
    assert_eq!(
        catalog::Cursor::decode(video_cursor),
        Some(catalog::Cursor::Video(video))
    );
    let last = g.get(&format!("{path}&before={video_cursor}")).await?;
    assert_eq!(last["items"][0]["video"]["id"], g.id("clip.mp4").await?);
    assert!(last["next"].is_null());

    fs::remove_file(g.state.settings.source.join("Ada/Trip/3.mp4"))?;
    g.rescan().await?;
    let first = g.get(&path).await?;
    assert_eq!(first["items"][0]["media_count"], 2);
    assert_eq!(
        g.get("/api/tags?scope=person&q=Ada").await?["items"][0]["video_count"],
        1
    );
    Ok(())
}

#[sqlx::test]
async fn explicit_sort_orders_are_stable_across_all_catalog_pages(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    sqlx::query(
        "UPDATE media SET modified_ns=CASE name
           WHEN '50%_off.jpg' THEN 20 WHEN 'clip.mp4' THEN 150 WHEN '10.jpg' THEN 190 ELSE 200 END",
    )
    .execute(&g.state.db)
    .await?;
    let album = g.album().await?;
    let cases: [(&str, &[&str]); 9] = [
        (
            "/api/media?sort=name_asc",
            &["2.jpg", "10.jpg", "50%_off.jpg", "clip.mp4"],
        ),
        (
            "/api/media?sort=name_desc",
            &["clip.mp4", "50%_off.jpg", "10.jpg", "2.jpg"],
        ),
        (
            "/api/media?sort=date_asc",
            &["50%_off.jpg", "clip.mp4", "10.jpg", "2.jpg"],
        ),
        (
            "/api/albums?sort=date_asc",
            &["Sam/Trip", "clip.mp4", "Ada/Trip"],
        ),
        (
            "/api/albums?sort=date_desc",
            &["Ada/Trip", "clip.mp4", "Sam/Trip"],
        ),
        (
            "/api/albums?sort=name_asc",
            &["clip.mp4", "Ada/Trip", "Sam/Trip"],
        ),
        (
            "/api/albums?sort=name_desc",
            &["Sam/Trip", "Ada/Trip", "clip.mp4"],
        ),
        ("/api/tags?scope=person&sort=date_desc", &["Sam", "Ada"]),
        ("/api/tags?scope=person&sort=name_desc", &["Sam", "Ada"]),
    ];
    for (url, expected) in cases {
        let mut path = format!("{url}&limit=1");
        for (index, label) in expected.iter().enumerate() {
            let page = g.get(&path).await?;
            let entry = &page["items"][0];
            assert_eq!(
                entry["source_path"]
                    .as_str()
                    .or_else(|| entry["name"].as_str()),
                Some(*label),
                "{path}"
            );
            if index == expected.len() - 1 {
                assert!(page["next"].is_null(), "{path}");
            } else {
                path = format!(
                    "{url}&limit=1&before={}",
                    page["next"].as_str().expect("next page")
                );
            }
        }
    }
    let photos = g
        .get(&format!("/api/media?gallery={album}&sort=name_desc"))
        .await?;
    assert_eq!(photos["items"][0]["name"], "10.jpg");
    Ok(())
}

#[sqlx::test]
async fn album_overview_omits_empty_and_video_only_folders(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let source = &g.state.settings.source;
    fs::create_dir(source.join("Ada/Empty"))?;
    fs::create_dir(source.join("Ada/Clips"))?;
    fs::write(source.join("Ada/Clips/Only.mp4"), b"fixture")?;
    fs::remove_file(source.join("Sam/Trip/50%_off.jpg"))?;
    g.rescan().await?;

    let page = g.get("/api/albums?limit=1").await?;
    assert_eq!(page["items"][0]["source_path"], "Ada/Trip");
    let cursor = page["next"].as_str().expect("album cursor");
    let following = g
        .get(&format!("/api/albums?limit=1&before={cursor}"))
        .await?;
    assert_eq!(following["items"][0]["video"]["name"], "Only.mp4");
    let folders = g.get("/api/tags?scope=album&q=Empty").await?;
    assert_eq!(folders["items"][0]["media_count"], 0);
    let ada = g.get("/api/tags?scope=person&q=Ada").await?;
    assert_eq!(ada["items"][0]["album_count"], 1);
    Ok(())
}

#[sqlx::test]
async fn gallery_intersection_and_album_cursor_keep_membership(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let first = g.get("/api/albums?limit=1").await?;
    let cursor = first["next"].as_str().expect("album cursor");
    let second = g
        .get(&format!("/api/albums?limit=1&before={cursor}"))
        .await?;
    assert_ne!(first["items"][0]["id"], second["items"][0]["id"]);
    let cursor = second["next"].as_str().expect("video cursor");
    let last = g
        .get(&format!("/api/albums?limit=1&before={cursor}"))
        .await?;
    assert_eq!(last["items"][0]["video"]["id"], g.id("clip.mp4").await?);
    assert_eq!(last["next"], Value::Null);
    let album = g.album().await?;
    let tag = catalog::create_tag(&g.state, "", "Shared").await?.id;
    let id = g.id("10.jpg").await?;
    catalog::bulk_label(
        &g.state,
        &[id, g.id("clip.mp4").await?],
        vec![tag],
        None,
        false,
    )
    .await?;
    let page = g
        .get(&format!("/api/media?album={album}&gallery={tag}&limit=1"))
        .await?;
    assert_eq!(page["items"][0]["id"], id);
    assert_eq!(page["next"], Value::Null);
    let before = catalog::Cursor::Media(id).encode();
    assert!(
        g.get(&format!("/api/media?before={before}")).await?["items"]
            .as_array()
            .expect("media")
            .iter()
            .all(|asset| asset["id"].as_i64().is_some_and(|item| item < id))
    );
    Ok(())
}

#[sqlx::test]
async fn cover_serves_upload_and_falls_back_to_available_media(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let album = g.album().await?;
    let path = format!("/api/tags/{album}/cover");
    let jpeg = [255, 216, 255, 255, 217];
    for (url, body, expected) in [
        (
            format!("{path}?media_id={}", g.id("clip.mp4").await?),
            jpeg.as_slice(),
            404,
        ),
        (format!("{path}?crop=junk"), jpeg.as_slice(), 400),
        (path.clone(), b"invalid".as_slice(), 400),
        (path.clone(), jpeg.as_slice(), 200),
    ] {
        let response = g
            .request(
                Request::post(url)
                    .header("cookie", &g.cookie)
                    .header("x-gallery-request", "1")
                    .body(Body::from(body.to_vec()))?,
            )
            .await?;
        assert_eq!(response.status(), expected);
    }
    let response = g
        .request(
            Request::get(&path)
                .header("cookie", &g.cookie)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.headers()["content-type"], "image/jpeg");
    assert_eq!(to_bytes(response.into_body(), 32).await?.as_ref(), jpeg);
    assert_eq!(
        g.post(&format!("{path}/reset"), json!({})).await?.status(),
        200
    );
    let response = g
        .request(
            Request::get(&path)
                .header("cookie", &g.cookie)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), 202);
    assert_eq!(response.headers()["cache-control"], "private, no-store");
    let empty = catalog::create_tag(&g.state, "", "Empty").await?.id;
    let response = g
        .request(
            Request::get(format!("/api/tags/{empty}/cover"))
                .header("cookie", &g.cookie)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), 404);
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
async fn retry_endpoint_restores_exhausted_preview_jobs(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let id = g.id("2.jpg").await?;
    sqlx::query("UPDATE previews SET attempts=3,error='decode failed' WHERE media_id=$1")
        .bind(id)
        .execute(&g.state.db)
        .await?;
    assert_eq!(
        g.get("/api/failures").await?,
        json!([["2.jpg", "grid", "decode failed"]])
    );
    let path = format!("/api/preview/{id}/1/grid");
    let request = || {
        Request::get(&path)
            .header("cookie", &g.cookie)
            .body(Body::empty())
    };
    assert_eq!(g.request(request()?).await?.status(), 422);
    assert_eq!(
        decode(g.post("/api/retry-previews", json!({})).await?).await?["queued"],
        1
    );
    assert_eq!(g.get("/api/failures").await?, json!([]));
    assert_eq!(g.request(request()?).await?.status(), 202);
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
async fn setup_rejects_an_unavailable_source(db: PgPool) -> Result<()> {
    let g = Gallery::unconfigured(db).await?;
    fs::rename(&g.state.settings.source, g.root.join("offline"))?;
    let response = g.post("/api/setup", json!({})).await?;
    assert_eq!(response.status(), 409);
    assert_eq!(decode(response).await?["code"], "setup_source_unavailable");
    assert_eq!(g.get("/api/status").await?["setup_complete"], false);
    assert_eq!(g.get("/api/status").await?["state"], "idle");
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
    let mut g = Gallery::new(db).await?;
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
    g.rescan().await?;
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
        .post(&format!("/api/asset/{asset}/label"), json!({"tag_id":blue}))
        .await?;
    assert_eq!(response.status(), 200);
    assert_eq!(
        catalog::bulk_label(&g.state, &[video], vec![travel], None, false).await?,
        1
    );
    install_tag_script(
        &mut g,
        "return {api_version = 1, tags_for_media = function() return {} end}",
    )?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    let page = g.get(&format!("/api/media?tags={blue}")).await?;
    assert_eq!(page["items"].as_array().expect("items").len(), 1);
    assert_eq!(page["items"][0]["id"], asset);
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
async fn failing_lua_scripts_do_not_reconcile_missing_files(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    fs::remove_file(g.state.settings.source.join("Ada/clip.mp4"))?;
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
    let mut g = Gallery::new(db).await?;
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
    g.rescan().await?;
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
async fn lua_descriptions_update_tags_and_manual_descriptions_take_precedence(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    install_tag_script(
        &mut g,
        "return {api_version=1,tags_for_media=function() return {{name='theme::Trip',description='  From Lua  '},{name='person::Ada',description='Person biography'}} end}",
    )?;
    g.rescan().await?;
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
    g.rescan().await?;
    assert_eq!(g.get(&url).await?["description"], "Manual");
    assert_eq!(
        decode(g.post(&url, json!({"description":""})).await?).await?["description"],
        "Updated from Lua"
    );

    install_tag_script(
        &mut g,
        "return {api_version=1,tags_for_media=function() return {'theme::Trip'} end}",
    )?;
    g.rescan().await?;
    assert_eq!(g.get(&url).await?["description"], "Updated from Lua");

    install_tag_script(
        &mut g,
        "return {api_version=1,tags_for_media=function() return {{name='theme::Trip',description=''}} end}",
    )?;
    g.rescan().await?;
    assert!(g.get(&url).await?["description"].is_null());
    Ok(())
}

#[sqlx::test]
async fn lua_description_priority_is_deterministic_and_failed_scans_keep_the_previous_text(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::new(db).await?;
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
    g.rescan().await?;
    let options = g.get("/api/options?q=Featured").await?;
    assert_eq!(options["tags"][0]["description"], "A from last plugin");
    let tag = options["tags"][0]["id"].as_i64().expect("tag ID");

    fs::write(
        last,
        "return {api_version=1,tags_for_media=function(media) return {{name='Featured',description=media.name=='50%_off.jpg' and string.rep('x', 4001) or 'Pending change'}} end}",
    )?;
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
    let mut g = Gallery::new(db).await?;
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
    g.rescan().await?;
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
    let cache = crate::media::preview_path(&g.state, chosen, 1, "grid");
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
    let mut g = Gallery::new(db).await?;
    let image = [255, 216, 255, 1, 255, 217];
    fs::write(g.state.settings.source.join(".cover.jpg"), image)?;
    install_tag_script(
        &mut g,
        "return {api_version=1,tags_for_media=function() return {{name='Featured',image='.cover.jpg'}} end}",
    )?;
    g.rescan().await?;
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
    let mut g = Gallery::new(db).await?;
    fs::write(
        g.root.join("first.lua"),
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.name == "2.jpg" then return {"rank::First", "rank::first"} end
    if media.name == "50%_off.jpg" then
        return {{name="theme::Ordered",image="Ada/Trip/10.jpg"}}
    end
    return {}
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
    return {}
end}
"#,
    )?;
    // The configuration takes precedence over the legacy single-script setting.
    install_tag_script(&mut g, "invalid legacy Lua")?;
    install_plugin_config(&mut g, &["first.lua", "second.lua"])?;
    g.rescan().await?;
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
        Some((g.id("10.jpg").await?, 1))
    );
    assert_eq!(
        g.get(&format!("/api/media?tags={second}")).await?["items"],
        json!([])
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

#[sqlx::test]
async fn passwordless_mode_allows_direct_access_and_keeps_write_header_check(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .password = None;
    let session = g
        .request(Request::get("/api/session").body(Body::empty())?)
        .await?;
    assert_eq!(session.status(), 200);
    assert_eq!(
        decode(session).await?,
        json!({"authenticated":true,"auth_required":false})
    );
    let refused = g
        .request(Request::post("/api/setup").body(Body::empty())?)
        .await?;
    assert_eq!(refused.status(), 403);
    g.cookie.clear();
    assert_eq!(g.post("/api/setup", json!({})).await?.status(), 200);
    tick(&g.state).await?;
    assert!(
        g.get("/api/media").await?["items"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
    );
    for (path, body) in [
        ("/api/login", json!({"password":""})),
        ("/api/logout", json!({})),
    ] {
        let response = g.post(path, body).await?;
        assert_eq!(response.status(), 200);
        assert!(response.headers().get("set-cookie").is_none());
        assert_eq!(decode(response).await?["auth_required"], false);
    }
    Ok(())
}

#[sqlx::test]
async fn one_character_admin_password_still_requires_login(db: PgPool) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .password = Some(Sha256::digest(b"x").into());
    g.cookie.clear();
    let denied = g
        .request(Request::get("/api/session").body(Body::empty())?)
        .await?;
    assert_eq!(denied.status(), 401);
    assert_eq!(
        g.post("/api/login", json!({"password":"wrong"}))
            .await?
            .status(),
        401
    );
    let response = g.post("/api/login", json!({"password":"x"})).await?;
    assert_eq!(response.status(), 200);
    assert!(response.headers().get("set-cookie").is_some());
    assert_eq!(decode(response).await?["auth_required"], true);
    Ok(())
}
