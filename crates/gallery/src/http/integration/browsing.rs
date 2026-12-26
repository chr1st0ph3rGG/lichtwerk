use super::*;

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
async fn deleted_media_cursor_resumes_and_mismatched_cursors_are_rejected(
    db: PgPool,
) -> Result<()> {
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
    let next = g.get(&format!("{path}&cursor={cursor}")).await?;
    assert_eq!(next["items"][0]["name"], "2.jpg");

    let wrong = catalog::Cursor::MediaDefault { id: 1 }.encode()?;
    let response = g
        .request(
            Request::get(format!("/api/tags?cursor={wrong}"))
                .header("cookie", &g.cookie)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), 400);
    assert_eq!(decode(response).await?["code"], "invalid_cursor");

    let missing_media = catalog::Cursor::MediaDefault { id: i64::MAX }.encode()?;
    let page = g
        .get(&format!("/api/media?limit=1&cursor={missing_media}"))
        .await?;
    assert_eq!(page["items"].as_array().expect("media page").len(), 1);

    let name_cursor = g.get("/api/media?sort=name_asc&limit=1").await?["next"]
        .as_str()
        .expect("name cursor")
        .to_owned();
    for path in [
        format!("/api/media?sort=date_desc&limit=1&cursor={name_cursor}"),
        format!("/api/media?limit=1&cursor={name_cursor}"),
        format!("/api/albums?cursor={name_cursor}"),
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
async fn malformed_cursor_payloads_return_invalid_cursor(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let nul_album = catalog::Cursor::AlbumsName {
        sort: catalog::Sort::NameAsc,
        key: "a\u{0}b".into(),
        is_video: false,
        id: 1,
        site_key: 0,
    }
    .encode()?;
    let nul_site = catalog::Cursor::SiteName {
        sort: None,
        key: "a\u{0}b".into(),
        id: 1,
    }
    .encode()?;
    for path in [
        format!("/api/albums?sort=name_asc&cursor={nul_album}"),
        format!("/api/sites?cursor={nul_site}"),
        "/api/media?cursor=not-a-cursor".to_owned(),
        "/api/media?cursor=bTE".to_owned(),
        "/api/media?cursor=".to_owned(),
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
    let cursor = catalog::Cursor::MediaDefault { id }.encode()?;
    assert!(
        g.get(&format!("/api/media?cursor={cursor}")).await?["items"]
            .as_array()
            .expect("media")
            .iter()
            .all(|asset| asset["id"].as_i64().is_some_and(|item| item < id))
    );
    Ok(())
}
