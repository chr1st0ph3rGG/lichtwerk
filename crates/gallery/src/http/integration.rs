use crate::scan::integration::{Gallery, decode};
use crate::scan::tick;
use crate::{auth, catalog, tag_media};
use anyhow::Result;
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{fs, net::IpAddr, sync::Arc};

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
async fn catalog_timings_are_returned_only_for_authenticated_list_requests(
    db: PgPool,
) -> Result<()> {
    let g = Gallery::new(db).await?;
    for path in [
        "/api/albums",
        "/api/tags?scope=person",
        "/api/sites",
        "/api/media",
    ] {
        let response = g
            .request(
                Request::get(path)
                    .header("cookie", &g.cookie)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), 200);
        let timings = response.headers()["server-timing"].to_str()?;
        for key in ["server;dur=", "pool;dur=", "db;dur="] {
            assert!(timings.contains(key), "{path}: {timings}");
        }
    }
    let response = g
        .request(Request::get("/api/albums").body(Body::empty())?)
        .await?;
    assert_eq!(response.status(), 401);
    assert!(!response.headers().contains_key("server-timing"));
    Ok(())
}

#[sqlx::test]
async fn album_cursor_follows_numeric_order(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let path = format!("/api/media?album={}&limit=1", g.album().await?);
    let first = g.get(&path).await?;
    assert_eq!(first["items"][0]["name"], "2.jpg");
    let cursor = first["next"].as_str().expect("media cursor");
    let last = g.get(&format!("{path}&cursor={cursor}")).await?;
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
    let cursor = catalog::Cursor::Media(id).encode();
    assert_eq!(
        g.get(&format!("{path}&cursor={cursor}")).await?["items"][0]["name"],
        "2.jpg"
    );
    tag_media::reset_order(&g.state, album).await?;
    assert_eq!(g.get(&path).await?["items"][0]["name"], "2.jpg");
    Ok(())
}

#[sqlx::test]
async fn stale_page_cursors_are_rejected_instead_of_ending_the_list(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let album = g.album().await?;
    let id = g.id("10.jpg").await?;
    tag_media::move_item(&g.state, album, id, -1).await?;
    let path = format!("/api/media?gallery={album}&limit=1");
    let first = g.get(&path).await?;
    assert_eq!(first["items"][0]["id"], id);
    let cursor = first["next"].as_str().expect("media cursor");
    sqlx::query("DELETE FROM media_tags WHERE tag_id=$1 AND media_id=$2")
        .bind(album)
        .bind(id)
        .execute(&g.state.db)
        .await?;
    let response = g
        .request(
            Request::get(format!("{path}&cursor={cursor}"))
                .header("cookie", &g.cookie)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), 400);
    assert_eq!(decode(response).await?["code"], "invalid_cursor");

    let missing_media = catalog::Cursor::Media(i64::MAX).encode();
    let missing_tag = catalog::Cursor::Tag(i64::MAX).encode();
    let missing_album = catalog::Cursor::Album(i64::MAX).encode();
    for path in [
        format!("/api/media?sort=name_asc&cursor={missing_media}"),
        format!("/api/media?sort=date_desc&cursor={missing_media}"),
        format!("/api/tags?cursor={missing_tag}"),
        format!("/api/albums?sort=name_asc&cursor={missing_album}"),
        format!("/api/albums?sort=date_asc&cursor={missing_album}"),
    ] {
        let response = g
            .request(
                Request::get(&path)
                    .header("cookie", &g.cookie)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), 400, "{path}");
        assert_eq!(decode(response).await?["code"], "invalid_cursor", "{path}");
    }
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
async fn bulk_removal_of_imported_album_survives_rescan(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let id = g.id("2.jpg").await?;
    let album = g.album().await?;
    let tag = catalog::create_tag(&g.state, "", "Blue").await?.id;
    catalog::bulk_label(&g.state, &[id], vec![tag], None, false).await?;
    assert_eq!(
        catalog::bulk_label(&g.state, &[id], vec![tag, album], None, true).await?,
        2
    );
    fs::write(
        g.state.settings.source.join("Ada/Trip/new.jpg"),
        b"new photo",
    )?;
    fs::write(
        g.state.settings.source.join("Ada/Trip/2.jpg"),
        b"replacement image",
    )?;
    g.rescan().await?;
    let page = g.get(&format!("/api/media?album={album}")).await?;
    let items = page["items"].as_array().expect("items");
    assert_eq!(items.len(), 2);
    assert!(items.iter().all(|item| item["id"] != id));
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
async fn health_reports_database_availability_without_a_session(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let health = || Request::get("/health").body(Body::empty());
    assert_eq!(g.request(health()?).await?.status(), 204);
    g.state.db.close().await;
    assert_eq!(g.request(health()?).await?.status(), 503);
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
        assert_eq!(response.headers()["content-type"], "video/mp4");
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
async fn tag_directory_filters_by_exact_namespace_and_paginates(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    for name in [
        "zza::One",
        "zza::Three",
        "zza::Two",
        "zzaother::Loose",
        "zzgeneral",
    ] {
        assert_eq!(
            g.post("/api/tags", json!({ "name": name })).await?.status(),
            200
        );
    }
    let first = g.get("/api/tags?namespace=zza&limit=2").await?;
    let names: Vec<&str> = first["items"]
        .as_array()
        .expect("first page")
        .iter()
        .map(|item| item["name"].as_str().expect("tag name"))
        .collect();
    assert_eq!(names, ["One", "Three"]);
    let cursor = first["next"].as_str().expect("cursor");
    let second = g
        .get(&format!("/api/tags?namespace=zza&limit=2&cursor={cursor}"))
        .await?;
    assert_eq!(second["items"].as_array().expect("second page").len(), 1);
    assert_eq!(second["items"][0]["name"], "Two");
    assert!(second["next"].is_null());
    let general = g.get("/api/tags?namespace=&q=zzgeneral").await?;
    assert_eq!(general["items"].as_array().expect("general").len(), 1);
    assert_eq!(general["items"][0]["name"], "zzgeneral");
    let other = g.get("/api/tags?namespace=zzaother").await?;
    assert_eq!(other["items"][0]["name"], "Loose");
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
        .get(&format!("/api/tags?scope=person&limit=100&cursor={cursor}"))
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
async fn tags_can_be_renamed_and_deleted(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let album = g.album().await?;
    let tag = catalog::create_tag(&g.state, "theme", "Sunset").await?.id;
    let response = g
        .post(&format!("/api/tags/{tag}"), json!({"name":"  Dusk  "}))
        .await?;
    assert_eq!(response.status(), 200);
    let updated = decode(response).await?;
    assert_eq!(updated["name"], "Dusk");
    assert_eq!(updated["namespace"], "theme");

    let other = catalog::create_tag(&g.state, "theme", "Dawn").await?.id;
    let response = g
        .post(&format!("/api/tags/{other}"), json!({"name":"Dusk"}))
        .await?;
    assert_eq!(response.status(), 409);
    assert_eq!(decode(response).await?["code"], "duplicate_tag");
    assert_eq!(
        g.post(&format!("/api/tags/{other}"), json!({"name":"theme::Dusk"}))
            .await?
            .status(),
        400
    );

    let ada: i64 =
        sqlx::query_scalar("SELECT id FROM tags WHERE namespace='person' AND name='Ada'")
            .fetch_one(&g.state.db)
            .await?;
    let response = g
        .post(&format!("/api/tags/{ada}"), json!({"name":"Ada Lovelace"}))
        .await?;
    assert_eq!(response.status(), 200);
    assert_eq!(decode(response).await?["name"], "Ada Lovelace");
    let response = g
        .post(&format!("/api/tags/{album}"), json!({"name":"Journey"}))
        .await?;
    assert_eq!(response.status(), 200);
    assert_eq!(decode(response).await?["name"], "Journey");
    g.rescan().await?;

    let people = g.get("/api/tags?scope=person").await?;
    let names: Vec<&str> = people["items"]
        .as_array()
        .expect("people")
        .iter()
        .map(|person| person["name"].as_str().expect("name"))
        .collect();
    assert_eq!(names, ["Ada Lovelace", "Sam"]);
    assert_eq!(
        g.get(&format!("/api/tags/{album}")).await?["name"],
        "Journey"
    );

    let media = g.id("2.jpg").await?;
    catalog::bulk_label(&g.state, &[media], vec![tag], None, false).await?;
    let delete = |id: i64| {
        Request::delete(format!("/api/tags/{id}"))
            .header("cookie", &g.cookie)
            .header("x-gallery-request", "1")
            .body(Body::empty())
    };
    let response = g.request(delete(tag)?).await?;
    assert_eq!(response.status(), 200);
    assert_eq!(decode(response).await?["deleted"], true);
    let response = g
        .request(
            Request::get(format!("/api/tags/{tag}"))
                .header("cookie", &g.cookie)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), 404);
    let labels = g.get(&format!("/api/asset/{media}/label")).await?;
    assert!(
        !labels["tags"]
            .as_array()
            .expect("tags")
            .iter()
            .any(|entry| entry["id"] == tag)
    );

    let response = g.request(delete(ada)?).await?;
    assert_eq!(response.status(), 200);
    let labels = g.get(&format!("/api/asset/{media}/label")).await?;
    assert!(labels["inferred_person"].is_null());
    assert_eq!(g.request(delete(999_999)?).await?.status(), 404);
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
async fn tag_rename_and_description_update_atomically(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let tag = catalog::create_tag(&g.state, "theme", "Sunset").await?.id;
    let response = g
        .post(
            &format!("/api/tags/{tag}"),
            json!({"name":"Dusk","description":"Evening"}),
        )
        .await?;
    assert_eq!(response.status(), 200);
    let updated = decode(response).await?;
    assert_eq!(updated["name"], "Dusk");
    assert_eq!(updated["description"], "Evening");

    let other = catalog::create_tag(&g.state, "theme", "Dawn").await?.id;
    let response = g
        .post(
            &format!("/api/tags/{other}"),
            json!({"name":"Dusk","description":"Must not stick"}),
        )
        .await?;
    assert_eq!(response.status(), 409);
    assert_eq!(decode(response).await?["code"], "duplicate_tag");
    let unchanged = g.get(&format!("/api/tags/{other}")).await?;
    assert_eq!(unchanged["name"], "Dawn");
    assert!(unchanged["description"].is_null());
    Ok(())
}

#[sqlx::test]
async fn preview_requests_reuse_jobs_and_cached_bytes(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let id = g.id("2.jpg").await?;
    let path = format!("/api/preview/{id}/1/grid");
    for status in [202, 202, 200] {
        if status == 200 {
            let cache =
                crate::media::preview_path(&g.state, id, 1, crate::media::Variant::Grid, "");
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
async fn typed_media_routes_preserve_invalid_input_responses(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let image = g.id("2.jpg").await?;
    let video = g.id("clip.mp4").await?;
    for path in [
        format!("/api/preview/{image}/1/video-start"),
        format!("/api/preview/{video}/1/large"),
        format!("/api/preview/{video}/1/animated"),
        format!("/api/preview/{video}/1/unknown"),
        format!("/api/unknown/{image}/label"),
    ] {
        let response = g
            .request(
                Request::get(&path)
                    .header("cookie", &g.cookie)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), 404, "{path}");
        assert_eq!(decode(response).await?["code"], "not_found");
    }
    let unknown = g.get("/api/media?kind=unknown").await?;
    assert_eq!(unknown["items"], json!([]));
    assert!(unknown["next"].is_null());
    let videos = g.get("/api/media?kind=video").await?;
    assert_eq!(videos["items"][0]["id"], video);
    assert_eq!(videos["items"][0]["kind"], "video");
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
async fn album_tags_group_photo_labels_without_album_memberships(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let album = g.album().await?;
    let photo = g.id("2.jpg").await?;
    let other = g.id("10.jpg").await?;
    let theme = catalog::create_tag(&g.state, "theme", "Sunset").await?.id;
    let person = catalog::create_person(&g.state, "Sam").await?.id;
    assert_eq!(
        g.post(
            &format!("/api/asset/{photo}/label"),
            json!({"tag_id":theme,"person_id":person})
        )
        .await?
        .status(),
        200
    );
    assert_eq!(
        g.post(
            &format!("/api/asset/{other}/label"),
            json!({"tag_id":theme})
        )
        .await?
        .status(),
        200
    );
    let groups = g.get(&format!("/api/albums/{album}/tags")).await?;
    fn names(group: &Value) -> Vec<&str> {
        group["tags"]
            .as_array()
            .expect("group tags")
            .iter()
            .map(|tag| tag["name"].as_str().expect("tag name"))
            .collect()
    }
    let groups = groups.as_array().expect("tag groups");
    assert_eq!(groups[0]["namespace"], "person");
    assert_eq!(names(&groups[0]), vec!["Ada", "Sam"]);
    let sunset = groups
        .iter()
        .find(|group| group["namespace"] == "theme")
        .expect("theme group");
    assert_eq!(names(sunset), vec!["Sunset"]);
    assert!(groups.iter().all(|group| {
        group["namespace"] != "album"
            && group["tags"]
                .as_array()
                .expect("group tags")
                .iter()
                .all(|tag| tag["id"] != album)
    }));
    let not_album = g
        .request(
            Request::get(format!("/api/albums/{person}/tags"))
                .header("cookie", &g.cookie)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(not_album.status(), 404);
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
    let videos = g.get(&format!("{path}&cursor={album_cursor}")).await?;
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
    let last = g.get(&format!("{path}&cursor={video_cursor}")).await?;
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
                    "{url}&limit=1&cursor={}",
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
        .get(&format!("/api/albums?limit=1&cursor={cursor}"))
        .await?;
    assert_eq!(following["items"][0]["video"]["name"], "Only.mp4");
    let folders = g.get("/api/tags?scope=album&q=Empty").await?;
    assert_eq!(folders["items"], json!([]));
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
        .get(&format!("/api/albums?limit=1&cursor={cursor}"))
        .await?;
    assert_ne!(first["items"][0]["id"], second["items"][0]["id"]);
    let cursor = second["next"].as_str().expect("video cursor");
    let last = g
        .get(&format!("/api/albums?limit=1&cursor={cursor}"))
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
    let cursor = catalog::Cursor::Media(id).encode();
    assert!(
        g.get(&format!("/api/media?cursor={cursor}")).await?["items"]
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
    assert_eq!(response.headers()["cache-control"], "private, no-cache");
    let uploaded_etag = response.headers()["etag"].clone();
    assert_eq!(to_bytes(response.into_body(), 32).await?.as_ref(), jpeg);
    let response = g
        .request(
            Request::get(&path)
                .header("cookie", &g.cookie)
                .header("if-none-match", &uploaded_etag)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), 304);
    assert_eq!(response.headers()["cache-control"], "private, no-cache");
    let response = g
        .request(
            Request::get(&path)
                .header("if-none-match", &uploaded_etag)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), 401);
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
    let (id, version) = tag_media::automatic_cover(&g.state, album)
        .await?
        .expect("automatic cover");
    let cache =
        crate::media::preview_path(&g.state, id, version, crate::media::Variant::Grid, "1.webp");
    fs::create_dir_all(cache.parent().expect("cache directory"))?;
    fs::write(cache, b"preview")?;
    sqlx::query(
        "INSERT INTO cached_previews(media_id,version,variant,bytes,file_suffix)
         VALUES($1,$2,'grid',7,'1.webp')",
    )
    .bind(id)
    .bind(version)
    .execute(&g.state.db)
    .await?;
    let response = g
        .request(
            Request::get(&path)
                .header("cookie", &g.cookie)
                .header("if-none-match", &uploaded_etag)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["cache-control"], "private, no-cache");
    let automatic_etag = response.headers()["etag"].clone();
    assert_eq!(to_bytes(response.into_body(), 32).await?, "preview");
    let response = g
        .request(
            Request::get(&path)
                .header("cookie", &g.cookie)
                .header("if-none-match", &automatic_etag)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), 304);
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
    let random = uuid::Uuid::new_v4().simple().to_string();
    let password = &random[..1];
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .password = Some(auth::hash_password(password)?);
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
    let response = g.post("/api/login", json!({"password":password})).await?;
    assert_eq!(response.status(), 200);
    assert!(response.headers().get("set-cookie").is_some());
    assert_eq!(decode(response).await?["auth_required"], true);
    Ok(())
}

#[sqlx::test]
async fn failed_logins_are_limited_per_client(db: PgPool) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    let password = uuid::Uuid::new_v4().to_string();
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .password = Some(auth::hash_password(&password)?);
    g.cookie.clear();
    let blocked: IpAddr = "192.0.2.1".parse()?;
    for _ in 0..5 {
        let response = g
            .post_from(blocked, "/api/login", json!({"password":"wrong"}))
            .await?;
        assert_eq!(response.status(), 401);
    }
    let limited = g
        .post_from(blocked, "/api/login", json!({"password":password}))
        .await?;
    assert_eq!(limited.status(), 429);
    assert!(limited.headers().get("retry-after").is_some());
    assert_eq!(decode(limited).await?["code"], "too_many_attempts");
    let other: IpAddr = "192.0.2.2".parse()?;
    let allowed = g
        .post_from(other, "/api/login", json!({"password":password}))
        .await?;
    assert_eq!(allowed.status(), 200);
    assert!(allowed.headers().get("set-cookie").is_some());
    Ok(())
}

#[sqlx::test]
async fn responses_include_security_headers(db: PgPool) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    let response = g
        .request(Request::get("/health").body(Body::empty())?)
        .await?;
    assert_eq!(response.status(), 204);
    let headers = response.headers();
    let csp = headers["content-security-policy"].to_str()?;
    assert!(csp.contains("default-src 'self'"));
    assert!(csp.contains("script-src 'self'"));
    assert!(csp.contains("frame-ancestors 'none'"));
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(headers["x-frame-options"], "DENY");
    assert_eq!(headers["referrer-policy"], "no-referrer");
    assert!(headers.contains_key("permissions-policy"));
    assert_eq!(headers["cross-origin-opener-policy"], "same-origin");
    assert_eq!(headers["cross-origin-resource-policy"], "same-origin");
    assert_eq!(headers["strict-transport-security"], "max-age=31536000");

    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .secure_cookie = false;
    let response = g
        .request(Request::get("/health").body(Body::empty())?)
        .await?;
    assert!(!response.headers().contains_key("strict-transport-security"));
    Ok(())
}

async fn collect_media_ids(g: &Gallery, base: &str) -> Result<Vec<i64>> {
    let mut ids = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let url = match &cursor {
            Some(cursor) => format!("{base}&cursor={cursor}"),
            None => base.to_owned(),
        };
        let page = g.get(&url).await?;
        for item in page["items"].as_array().expect("media page") {
            ids.push(item["id"].as_i64().expect("media id"));
        }
        cursor = page["next"].as_str().map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    Ok(ids)
}

async fn scoped_album(g: &Gallery, name: &str, site: i64, photos: &[i64]) -> Result<i64> {
    let album = catalog::create_tag(&g.state, "album", name).await?.id;
    let response = g
        .post(&format!("/api/album/{album}/label"), json!({"tag_id":site}))
        .await?;
    assert_eq!(response.status(), 200);
    for id in photos {
        sqlx::query("DELETE FROM media_tags WHERE media_id=$1 AND tag_namespace='album'")
            .bind(id)
            .execute(&g.state.db)
            .await?;
    }
    catalog::bulk_label(&g.state, photos, vec![site, album], None, false).await?;
    Ok(album)
}

#[sqlx::test]
async fn concrete_site_albums_and_derived_people(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let a = catalog::create_tag(&g.state, "site", "Site A").await?.id;
    let b = catalog::create_tag(&g.state, "site", "Site B").await?.id;
    let one = g.id("2.jpg").await?;
    let two = g.id("10.jpg").await?;
    let first = scoped_album(&g, "Holiday", a, &[one]).await?;
    let second = scoped_album(&g, "Holiday", b, &[two]).await?;
    assert_ne!(first, second);
    let anna = catalog::create_person(&g.state, "Anna").await?.id;
    catalog::bulk_label(&g.state, &[one], vec![anna], None, false).await?;
    let albums = g.get(&format!("/api/albums?person={anna}")).await?;
    assert_eq!(albums["items"].as_array().expect("albums").len(), 1);
    assert_eq!(albums["items"][0]["id"], first);
    assert_eq!(albums["items"][0]["site_id"], a);
    let people = g.get("/api/tags?scope=person&q=Anna").await?;
    assert_eq!(people["items"][0]["album_count"], 1);
    assert_eq!(people["items"][0]["image_count"], 1);
    let labels = g.get(&format!("/api/album/{first}/label")).await?;
    assert_eq!(labels["people"], json!([]));
    let explicit = g
        .post(
            &format!("/api/album/{first}/label"),
            json!({"person_id":anna}),
        )
        .await?;
    assert_eq!(explicit.status(), 200);
    assert_eq!(
        g.get(&format!("/api/albums?person={anna}")).await?["items"]
            .as_array()
            .expect("albums")
            .len(),
        1
    );
    assert_eq!(
        g.get("/api/tags?scope=person&q=Anna").await?["items"][0]["album_count"],
        1
    );
    for (site, album, photo) in [(a, first, one), (b, second, two)] {
        let detail = g.get(&format!("/api/albums/{album}")).await?;
        assert_eq!(detail["site_id"], json!(site));
        assert_eq!(detail["media_count"], 1);
        let cards = g.get(&format!("/api/sites/{site}/albums")).await?;
        assert_eq!(cards["items"][0]["id"], album);
        assert_eq!(cards["items"][0]["media_count"], 1);
        let media = collect_media_ids(&g, &format!("/api/media?gallery={album}&limit=1")).await?;
        assert_eq!(media, vec![photo]);
        assert_eq!(
            g.get(&format!("/api/sites/{site}")).await?["album_count"],
            1
        );
    }
    let response = g
        .request(
            Request::get(format!("/api/sites/{b}/albums/{first}"))
                .header("cookie", &g.cookie)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), 404);
    catalog::bulk_label(&g.state, &[one], vec![anna], None, true).await?;
    assert_eq!(
        g.get("/api/tags?scope=person&q=Anna").await?["items"][0]["album_count"],
        1
    );
    let result = g
        .post(
            &format!("/api/album/{first}/label"),
            json!({"person_id":anna,"remove":true}),
        )
        .await?;
    assert_eq!(result.status(), 200);
    assert_eq!(
        g.get("/api/tags?scope=person&q=Anna").await?["items"][0]["album_count"],
        0
    );
    // A reverse direct album label is independent of photo assignment, but
    // must not expose an empty album or one from a different Site.
    sqlx::query(
        "INSERT INTO tag_links(owner_tag_id,tag_id,owner_namespace,tag_namespace)
         VALUES($1,$2,'person','album')",
    )
    .bind(anna)
    .bind(second)
    .execute(&g.state.db)
    .await?;
    let cards = g.get(&format!("/api/albums?person={anna}")).await?;
    assert_eq!(cards["items"].as_array().expect("albums").len(), 1);
    assert_eq!(cards["items"][0]["id"], second);
    let cards = g
        .get(&format!("/api/sites/{b}/albums?person={anna}"))
        .await?;
    assert_eq!(cards["items"][0]["id"], second);
    assert_eq!(
        g.get(&format!("/api/sites/{a}/albums?person={anna}"))
            .await?["items"],
        json!([])
    );
    assert_eq!(
        g.get("/api/sites?q=Site%20B").await?["items"][0]["album_count"],
        1
    );
    sqlx::query("UPDATE media SET available=false WHERE id=$1")
        .bind(two)
        .execute(&g.state.db)
        .await?;
    assert_eq!(
        g.get(&format!("/api/albums?person={anna}")).await?["items"],
        json!([])
    );
    assert_eq!(
        g.get("/api/tags?scope=person&q=Anna").await?["items"][0]["album_count"],
        0
    );
    assert_eq!(
        g.get("/api/sites?q=Site%20B").await?["items"][0]["album_count"],
        0
    );
    Ok(())
}

#[sqlx::test]
async fn concrete_site_constraints_are_atomic(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let a = catalog::create_tag(&g.state, "site", "A").await?.id;
    let b = catalog::create_tag(&g.state, "site", "B").await?.id;
    let photo = g.id("2.jpg").await?;
    let other = g.id("10.jpg").await?;
    let album = scoped_album(&g, "Scoped", a, &[photo]).await?;
    let unscoped = g.album().await?;
    for (media, tag) in [(photo, b), (photo, unscoped), (other, album)] {
        let result = g
            .post(&format!("/api/asset/{media}/label"), json!({"tag_id":tag}))
            .await?;
        assert_eq!(result.status(), 400);
    }
    let result = g
        .post(
            "/api/media/labels",
            json!({
                "media_ids":[photo,other],"tag_ids":[b],"new_tag":"Should roll back"
            }),
        )
        .await?;
    assert_eq!(result.status(), 400);
    assert_eq!(
        g.get("/api/options?q=Should%20roll%20back").await?["tags"],
        json!([])
    );
    assert_eq!(g.get(&format!("/api/sites/{a}")).await?["album_count"], 1);
    let result = g
        .post(
            &format!("/api/asset/{photo}/label"),
            json!({"tag_id":a,"remove":true}),
        )
        .await?;
    assert_eq!(result.status(), 400);
    catalog::bulk_label(&g.state, &[photo], vec![album, a], None, true).await?;
    assert_eq!(g.get(&format!("/api/sites/{a}")).await?["album_count"], 0);
    catalog::bulk_label(&g.state, &[photo], vec![unscoped], None, false).await?;
    Ok(())
}

#[sqlx::test]
async fn legacy_site_assertions_and_album_cover_membership_are_enforced(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let a = catalog::create_tag(&g.state, "site", "Site A").await?.id;
    let b = catalog::create_tag(&g.state, "site", "Site B").await?.id;
    let one = g.id("2.jpg").await?;
    let two = g.id("10.jpg").await?;
    let first = scoped_album(&g, "First", a, &[one]).await?;
    let second = scoped_album(&g, "Second", b, &[two]).await?;
    const JPEG: [u8; 5] = [255, 216, 255, 255, 217];

    assert_eq!(
        g.get(&format!("/api/media?gallery={first}&site={a}"))
            .await?["items"][0]["id"],
        one
    );
    for path in [
        format!("/api/media?gallery={first}&site={b}"),
        format!("/api/media?site={a}"),
    ] {
        let response = g
            .request(
                Request::get(path)
                    .header("cookie", &g.cookie)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), 404);
    }
    assert_eq!(
        g.post(&format!("/api/albums/{first}/previews?site={a}"), json!({}))
            .await?
            .status(),
        200
    );
    assert_eq!(
        g.post(&format!("/api/albums/{first}/previews?site={b}"), json!({}))
            .await?
            .status(),
        404
    );
    assert_eq!(
        g.get(&format!("/api/albums/{first}/tags?site={a}"))
            .await
            .is_ok(),
        true
    );
    let wrong_tags = g
        .request(
            Request::get(format!("/api/albums/{first}/tags?site={b}"))
                .header("cookie", &g.cookie)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(wrong_tags.status(), 404);

    let save_cover = |query: String| {
        Request::post(format!("/api/tags/{first}/cover{query}"))
            .header("cookie", &g.cookie)
            .header("x-gallery-request", "1")
            .body(Body::from(JPEG.to_vec()))
            .expect("cover request")
    };
    assert_eq!(
        g.request(save_cover(format!("?site={b}"))).await?.status(),
        404
    );
    assert!(tag_media::stored_cover(&g.state, first).await?.is_none());
    assert_eq!(
        g.request(save_cover(format!("?site={a}&media_id={one}")))
            .await?
            .status(),
        200
    );
    let stored = tag_media::stored_cover(&g.state, first)
        .await?
        .expect("cover");
    assert_eq!(stored.selected_media_id, Some(one));

    let foreign_photo = Request::post(format!("/api/tags/{second}/cover?media_id={one}"))
        .header("cookie", &g.cookie)
        .header("x-gallery-request", "1")
        .body(Body::from(JPEG.to_vec()))?;
    assert_eq!(g.request(foreign_photo).await?.status(), 404);
    assert!(tag_media::stored_cover(&g.state, second).await?.is_none());
    let custom_upload = Request::post(format!("/api/tags/{second}/cover"))
        .header("cookie", &g.cookie)
        .header("x-gallery-request", "1")
        .body(Body::from(JPEG.to_vec()))?;
    assert_eq!(g.request(custom_upload).await?.status(), 200);

    let wrong_reset = g
        .post(
            &format!("/api/tags/{first}/cover/reset?site={b}"),
            json!({}),
        )
        .await?;
    assert_eq!(wrong_reset.status(), 404);
    assert!(tag_media::stored_cover(&g.state, first).await?.is_some());
    for (query, status) in [("?site={b}", 404), ("?site={a}", 200), ("", 200)] {
        let query = query
            .replace("{b}", &b.to_string())
            .replace("{a}", &a.to_string());
        let response = g
            .request(
                Request::get(format!("/api/tags/{first}/cover{query}"))
                    .header("cookie", &g.cookie)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), status, "{query}");
    }
    sqlx::query("DELETE FROM media_tags WHERE media_id=$1 AND tag_id=$2 AND tag_namespace='album'")
        .bind(one)
        .bind(first)
        .execute(&g.state.db)
        .await?;
    assert!(tag_media::stored_cover(&g.state, first).await?.is_none());
    Ok(())
}

#[sqlx::test]
async fn concrete_site_album_counts_and_order_follow_actual_memberships(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let site = catalog::create_tag(&g.state, "site", "Site").await?.id;
    let one = g.id("2.jpg").await?;
    let two = g.id("10.jpg").await?;
    let album = scoped_album(&g, "Gallery", site, &[one, two]).await?;
    let path = format!("/api/media?gallery={album}&limit=1");
    assert_eq!(collect_media_ids(&g, &path).await?, vec![one, two]);
    tag_media::move_item(&g.state, album, two, -1).await?;
    assert_eq!(collect_media_ids(&g, &path).await?, vec![two, one]);
    tag_media::reset_order(&g.state, album).await?;
    assert_eq!(collect_media_ids(&g, &path).await?, vec![one, two]);
    let bytes = [0xff, 0xd8, 0xff, 0xd9];
    tag_media::save_cover(&g.state, album, &bytes, Some(one), None).await?;
    assert_eq!(
        tag_media::stored_cover(&g.state, album)
            .await?
            .expect("cover")
            .image,
        Some(bytes.to_vec())
    );
    assert!(tag_media::automatic_cover(&g.state, album).await?.is_some());
    tag_media::reset_cover(&g.state, album).await?;
    assert!(tag_media::stored_cover(&g.state, album).await?.is_none());
    assert!(crate::media::warm_album(&g.state, album).await?.is_some());
    for id in [one, two] {
        sqlx::query("UPDATE media SET available=false WHERE id=$1")
            .bind(id)
            .execute(&g.state.db)
            .await?;
    }
    assert_eq!(
        g.get(&format!("/api/sites/{site}")).await?["album_count"],
        0
    );
    assert_eq!(
        g.get(&format!("/api/sites/{site}/albums")).await?["items"],
        json!([])
    );
    sqlx::query("UPDATE media SET available=true WHERE id=$1")
        .bind(one)
        .execute(&g.state.db)
        .await?;
    assert_eq!(
        g.get(&format!("/api/sites/{site}")).await?["album_count"],
        1
    );
    assert_eq!(
        g.get(&format!("/api/albums/{album}")).await?["media_count"],
        1
    );
    Ok(())
}
