use super::*;

#[sqlx::test]
async fn labels_cover_scope_conflicts_site_creation_and_self_albums(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let first = g.id("2.jpg").await?;
    let second = g.id("10.jpg").await?;
    let site_a = create_tag(&g.state, "site", "Site A").await?.id;
    let site_b = create_tag(&g.state, "site", "Site B").await?.id;
    sqlx::query("DELETE FROM media_tags WHERE media_id=ANY($1) AND tag_namespace='album'")
        .bind(&[first, second][..])
        .execute(&g.state.db)
        .await?;

    let created = bulk_label(
        &g.state,
        &[first],
        vec![],
        Some(("site", "Site New")),
        false,
    )
    .await?;
    assert_eq!(created, 1);
    let created_site: i64 = sqlx::query_scalar("SELECT site_id FROM media WHERE id=$1")
        .bind(first)
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(
        created_site,
        create_tag(&g.state, "site", "Site New").await?.id
    );

    let conflict = bulk_label(&g.state, &[second], vec![site_a, site_b], None, false)
        .await
        .expect_err("multiple sites must conflict");
    assert_scope_conflict(conflict);

    bulk_label(&g.state, &[second], vec![site_a], None, false).await?;
    let mixed = bulk_label(
        &g.state,
        &[first, second],
        vec![],
        Some(("album", "Mixed")),
        false,
    )
    .await
    .expect_err("media on different sites must conflict");
    assert_scope_conflict(mixed);

    let album = g.album().await?;
    let before_links: i64 =
        sqlx::query_scalar("SELECT count(*) FROM tag_links WHERE owner_tag_id=$1")
            .bind(album)
            .fetch_one(&g.state.db)
            .await?;
    label(
        &g.state,
        Target::Album,
        album,
        Label {
            person_id: None,
            tag: None,
            tag_id: Some(album),
            remove: false,
        },
    )
    .await?;
    let after_links: i64 =
        sqlx::query_scalar("SELECT count(*) FROM tag_links WHERE owner_tag_id=$1")
            .bind(album)
            .fetch_one(&g.state.db)
            .await?;
    assert_eq!(after_links, before_links);
    let self_links: i64 =
        sqlx::query_scalar("SELECT count(*) FROM tag_links WHERE owner_tag_id=$1 AND tag_id=$1")
            .bind(album)
            .fetch_one(&g.state.db)
            .await?;
    assert_eq!(self_links, 0);
    Ok(())
}
