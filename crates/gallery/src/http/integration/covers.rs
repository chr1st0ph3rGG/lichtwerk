use super::*;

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
async fn album_cover_membership_is_enforced(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let a = catalog::create_tag(&g.state, "site", "Site A").await?.id;
    let b = catalog::create_tag(&g.state, "site", "Site B").await?.id;
    let one = g.id("2.jpg").await?;
    let two = g.id("10.jpg").await?;
    let first = scoped_album(&g, "First", a, &[one]).await?;
    let second = scoped_album(&g, "Second", b, &[two]).await?;
    const JPEG: [u8; 5] = [255, 216, 255, 255, 217];
    let cover_request = |path: String| {
        Request::post(path)
            .header("cookie", &g.cookie)
            .header("x-gallery-request", "1")
            .body(Body::from(JPEG.to_vec()))
            .expect("cover request")
    };

    let foreign_photo = cover_request(format!("/api/tags/{second}/cover?media_id={one}"));
    assert_eq!(g.request(foreign_photo).await?.status(), 404);
    assert!(tag_media::stored_cover(&g.state, second).await?.is_none());

    let member_photo = cover_request(format!("/api/tags/{first}/cover?media_id={one}"));
    assert_eq!(g.request(member_photo).await?.status(), 200);
    let stored = tag_media::stored_cover(&g.state, first)
        .await?
        .expect("cover");
    assert_eq!(stored.selected_media_id, Some(one));

    let custom_upload = cover_request(format!("/api/tags/{second}/cover"));
    assert_eq!(g.request(custom_upload).await?.status(), 200);
    assert!(
        tag_media::stored_cover(&g.state, second)
            .await?
            .expect("cover")
            .image
            .is_some()
    );

    sqlx::query("DELETE FROM media_tags WHERE media_id=$1 AND tag_id=$2 AND tag_namespace='album'")
        .bind(one)
        .bind(first)
        .execute(&g.state.db)
        .await?;
    assert!(tag_media::stored_cover(&g.state, first).await?.is_none());
    Ok(())
}

#[sqlx::test]
async fn non_album_cover_validates_catalog_media_assets(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let tag = catalog::create_tag(&g.state, "theme", "Manual Photo Cover")
        .await?
        .id;
    let image = g.id("2.jpg").await?;
    let video = g.id("clip.mp4").await?;
    let jpeg = [255, 216, 255, 255, 217];
    let request = |media_id: i64| {
        Request::post(format!("/api/tags/{tag}/cover?media_id={media_id}"))
            .header("cookie", &g.cookie)
            .header("x-gallery-request", "1")
            .body(Body::from(jpeg.to_vec()))
            .expect("cover request")
    };
    assert_eq!(g.request(request(video)).await?.status(), 404);
    assert_eq!(g.request(request(2_000_000)).await?.status(), 404);
    assert_eq!(g.request(request(image)).await?.status(), 200);
    let stored = tag_media::stored_cover(&g.state, tag)
        .await?
        .expect("cover");
    assert_eq!(stored.selected_media_id, Some(image));

    let source = g.state.settings.source.clone();
    fs::rename(&source, source.with_extension("offline"))?;
    let response = g
        .request(
            Request::get(format!("/api/tags/{tag}/cover"))
                .header("cookie", &g.cookie)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), 404);
    Ok(())
}
