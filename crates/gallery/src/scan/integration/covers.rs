use super::*;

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
