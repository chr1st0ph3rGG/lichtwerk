use super::*;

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
