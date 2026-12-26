use super::*;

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
async fn invalid_bulk_requests_are_rejected(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    for (payload, code) in [
        (
            json!({"media_ids":[],"new_tag":"Should Not Exist"}),
            "invalid_bulk_selection",
        ),
        (
            json!({"media_ids":[1],"new_tag":"Should Not Exist","remove":true}),
            "invalid_bulk_selection",
        ),
        (json!({"media_ids":[1],"new_tag":"person::"}), "invalid_tag"),
        (
            json!({"media_ids":(1..=10001).collect::<Vec<_>>(),"new_tag":"Should Not Exist"}),
            "bulk_selection_too_large",
        ),
    ] {
        let response = g.post("/api/media/labels", payload).await?;
        assert_eq!(response.status(), 400);
        assert_eq!(decode(response).await?["code"], code);
    }
    let created: i64 =
        sqlx::query_scalar("SELECT count(*) FROM tags WHERE name='Should Not Exist'")
            .fetch_one(&g.state.db)
            .await?;
    assert_eq!(created, 0);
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
async fn label_scope_conflicts_map_to_invalid_assignment(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let site_a = catalog::create_tag(&g.state, "site", "Site A").await?.id;
    let site_b = catalog::create_tag(&g.state, "site", "Site B").await?.id;
    let first = g.id("2.jpg").await?;
    let second = g.id("10.jpg").await?;
    for id in [first, second] {
        sqlx::query("DELETE FROM media_tags WHERE media_id=$1 AND tag_namespace='album'")
            .bind(id)
            .execute(&g.state.db)
            .await?;
    }
    catalog::bulk_label(&g.state, &[first], vec![site_a], None, false).await?;
    catalog::bulk_label(&g.state, &[second], vec![site_b], None, false).await?;

    let response = g
        .post(
            "/api/media/labels",
            json!({"media_ids":[first, second], "new_tag":"album::Mixed"}),
        )
        .await?;
    assert_eq!(response.status(), 400);
    let body = decode(response).await?;
    assert_eq!(body["code"], "invalid_assignment");
    assert_eq!(
        body["error"],
        "Media and albums must have the same optional Site; remove incompatible assignments first"
    );
    let mixed: i64 =
        sqlx::query_scalar("SELECT count(*) FROM tags WHERE namespace='album' AND name='Mixed'")
            .fetch_one(&g.state.db)
            .await?;
    assert_eq!(mixed, 0);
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
async fn foreign_key_violations_map_to_invalid_assignment(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let error = sqlx::query(
        "INSERT INTO media_tags(media_id,tag_id,imported,tag_namespace) VALUES($1,$2,false,'person')",
    )
    .bind(i64::MAX)
    .bind(i64::MAX)
    .execute(&g.state.db)
    .await
    .expect_err("missing media and tag");
    let mapped: super::super::Error = error.into();
    assert_eq!(mapped.0, axum::http::StatusCode::BAD_REQUEST);
    assert_eq!(mapped.1, "invalid_assignment");
    assert_eq!(mapped.2, "The referenced assignment does not exist");
    Ok(())
}

#[sqlx::test]
async fn invalid_tag_updates_and_foreign_directory_cursors_are_rejected(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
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

    let tag = catalog::create_tag(&g.state, "theme", "Rename Me")
        .await?
        .id;
    let response = g
        .post(&format!("/api/tags/{tag}"), json!({"name":""}))
        .await?;
    assert_eq!(response.status(), 400);
    assert_eq!(decode(response).await?["code"], "invalid_tag");

    let response = g
        .post("/api/tags/2000000", json!({"description":"Missing"}))
        .await?;
    assert_eq!(response.status(), 404);
    assert_eq!(decode(response).await?["code"], "not_found");
    Ok(())
}

#[sqlx::test]
async fn tag_order_endpoint_resets_and_rejects_invalid_moves(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let album = g.album().await?;
    let path = format!("/api/tags/{album}/order");
    assert_eq!(g.post(&path, json!({})).await?.status(), 200);
    let photo = g.id("2.jpg").await?;
    let response = g
        .post(&path, json!({"media_id": photo, "direction": 2}))
        .await?;
    assert_eq!(response.status(), 400);
    assert_eq!(decode(response).await?["code"], "invalid_order");
    Ok(())
}
