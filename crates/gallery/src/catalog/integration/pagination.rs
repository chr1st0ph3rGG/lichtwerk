use super::*;

#[sqlx::test]
async fn sites_and_site_albums_paginate_across_sorts_and_cursors(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let site = create_tag(&g.state, "site", "Alpha Site").await?.id;
    let site_b = create_tag(&g.state, "site", "Beta Site").await?.id;
    let first = g.id("2.jpg").await?;
    let second = g.id("10.jpg").await?;
    let holiday = scoped_album(&g, "Holiday", site, &[first]).await?;
    let weekend = scoped_album(&g, "Weekend", site, &[second]).await?;
    set_modified_ns(&g, &[(first, 2_000), (second, 1_000)]).await?;

    let filter = |sort: Option<Sort>, limit: u32| Filter {
        sort,
        limit: Some(limit),
        ..Filter::default()
    };

    let page = sites(&g.state, filter(Some(Sort::NameAsc), 1), None).await?;
    assert_eq!(item_ids(&page)?, vec![site]);
    assert_eq!(serde_json::to_value(&page.items[0])?["name"], "Alpha Site");
    assert_eq!(
        page.next,
        Some(Cursor::SiteName {
            sort: Some(Sort::NameAsc),
            key: "alpha site".into(),
            id: site,
        })
    );
    let page = sites(&g.state, filter(Some(Sort::NameAsc), 1), page.next).await?;
    assert_eq!(item_ids(&page)?, vec![site_b]);
    assert_eq!(serde_json::to_value(&page.items[0])?["name"], "Beta Site");
    assert!(page.next.is_none());

    let page = sites(&g.state, filter(Some(Sort::DateDesc), 1), None).await?;
    assert_eq!(item_ids(&page)?, vec![site_b]);
    assert_eq!(
        page.next,
        Some(Cursor::SiteDate {
            sort: Sort::DateDesc,
            id: site_b,
        })
    );
    let page = sites(&g.state, filter(Some(Sort::DateDesc), 1), page.next).await?;
    assert_eq!(item_ids(&page)?, vec![site]);
    assert!(page.next.is_none());

    match catalog_site_albums(&g.state, site_b + 1000, Filter::default()).await {
        Err(PageError::Database(sqlx::Error::RowNotFound)) => {}
        other => panic!("expected missing site, got {other:?}", other = other.err()),
    }

    let page = site_albums(&g.state, site, filter(Some(Sort::NameAsc), 1), None).await?;
    assert_eq!(item_ids(&page)?, vec![holiday]);
    assert_eq!(serde_json::to_value(&page.items[0])?["name"], "Holiday");
    assert_eq!(
        page.next,
        Some(Cursor::SiteAlbumsName {
            site,
            sort: Sort::NameAsc,
            key: "holiday".into(),
            id: holiday,
        })
    );
    let page = site_albums(&g.state, site, filter(Some(Sort::NameAsc), 1), page.next).await?;
    assert_eq!(item_ids(&page)?, vec![weekend]);
    assert_eq!(serde_json::to_value(&page.items[0])?["name"], "Weekend");
    assert!(page.next.is_none());

    let page = site_albums(&g.state, site, filter(Some(Sort::DateDesc), 1), None).await?;
    assert_eq!(item_ids(&page)?, vec![holiday]);
    assert_eq!(
        page.next,
        Some(Cursor::SiteAlbumsDate {
            site,
            sort: Sort::DateDesc,
            key: 2_000,
            id: holiday,
        })
    );
    let page = site_albums(&g.state, site, filter(Some(Sort::DateDesc), 1), page.next).await?;
    assert_eq!(item_ids(&page)?, vec![weekend]);
    assert!(page.next.is_none());

    let page = site_albums(
        &g.state,
        site,
        Filter {
            limit: Some(10),
            ..Filter::default()
        },
        None,
    )
    .await?;
    assert_eq!(item_ids(&page)?, vec![weekend, holiday]);
    assert!(page.next.is_none());
    let page = site_albums(
        &g.state,
        site,
        Filter {
            limit: Some(10),
            ..Filter::default()
        },
        Some(Cursor::SiteAlbumsDefault { site, id: weekend }),
    )
    .await?;
    assert_eq!(item_ids(&page)?, vec![holiday]);
    assert!(page.next.is_none());
    Ok(())
}

#[sqlx::test]
async fn albums_paginate_site_album_cursors_with_each_sort(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let site = create_tag(&g.state, "site", "Gallery Site").await?.id;
    let photo = g.id("2.jpg").await?;
    let holiday = scoped_album(&g, "Holiday", site, &[photo]).await?;
    let ada_trip = album_path(&g, "Ada/Trip").await?;
    let sam_trip = album_path(&g, "Sam/Trip").await?;
    let ten = g.id("10.jpg").await?;
    let fifty = g.id("50%_off.jpg").await?;
    let clip = g.id("clip.mp4").await?;
    set_modified_ns(
        &g,
        &[(photo, 3_000), (ten, 2_000), (fifty, 1_000), (clip, 4_000)],
    )
    .await?;
    let mut trips = [ada_trip, sam_trip];
    trips.sort_unstable();
    let (trip_low, trip_high) = (trips[0], trips[1]);

    let page = albums(
        &g.state,
        Filter {
            limit: Some(1),
            ..Filter::default()
        },
        None,
    )
    .await?;
    assert_eq!(item_ids(&page)?, vec![holiday]);
    assert_eq!(
        page.next,
        Some(Cursor::AlbumsDefault {
            is_video: false,
            id: holiday,
            site_key: site,
        })
    );
    let page = albums(
        &g.state,
        Filter {
            limit: Some(1),
            ..Filter::default()
        },
        page.next,
    )
    .await?;
    assert_eq!(item_ids(&page)?, vec![trip_high]);
    assert_eq!(
        page.next,
        Some(Cursor::AlbumsDefault {
            is_video: false,
            id: trip_high,
            site_key: 0,
        })
    );

    let page = albums(
        &g.state,
        Filter {
            sort: Some(Sort::NameAsc),
            limit: Some(1),
            ..Filter::default()
        },
        Some(Cursor::AlbumsName {
            sort: Sort::NameAsc,
            key: "holiday".into(),
            is_video: false,
            id: holiday,
            site_key: site,
        }),
    )
    .await?;
    assert_eq!(item_ids(&page)?, vec![trip_low]);
    assert_eq!(
        page.next,
        Some(Cursor::AlbumsName {
            sort: Sort::NameAsc,
            key: "trip".into(),
            is_video: false,
            id: trip_low,
            site_key: 0,
        })
    );

    let page = albums(
        &g.state,
        Filter {
            sort: Some(Sort::DateDesc),
            limit: Some(1),
            ..Filter::default()
        },
        Some(Cursor::AlbumsDate {
            sort: Sort::DateDesc,
            key: 3_000,
            is_video: false,
            id: holiday,
            site_key: site,
        }),
    )
    .await?;
    assert_eq!(item_ids(&page)?, vec![ada_trip]);
    assert_eq!(
        page.next,
        Some(Cursor::AlbumsDate {
            sort: Sort::DateDesc,
            key: 2_000,
            is_video: false,
            id: ada_trip,
            site_key: 0,
        })
    );
    Ok(())
}

#[sqlx::test]
async fn directory_paginates_album_cards_and_tags(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let site = create_tag(&g.state, "site", "Gallery Site").await?.id;
    let photo = g.id("2.jpg").await?;
    let holiday = scoped_album(&g, "Holiday", site, &[photo]).await?;
    let ada_trip = album_path(&g, "Ada/Trip").await?;
    let sam_trip = album_path(&g, "Sam/Trip").await?;
    let mut trips = [ada_trip, sam_trip];
    trips.sort_unstable();
    let (trip_low, trip_high) = (trips[0], trips[1]);

    let album_filter = |sort: Option<Sort>, limit: u32| Filter {
        scope: Some("album".to_owned()),
        sort,
        limit: Some(limit),
        ..Filter::default()
    };
    let page = directory(&g.state, album_filter(Some(Sort::NameAsc), 1), None).await?;
    assert_eq!(item_ids(&page)?, vec![holiday]);
    assert_eq!(serde_json::to_value(&page.items[0])?["name"], "Holiday");
    assert_eq!(
        page.next,
        Some(Cursor::DirectoryAlbumName {
            scope: Some("album".into()),
            namespace: None,
            sort: Some(Sort::NameAsc),
            key: "holiday".into(),
            id: holiday,
            site_key: site,
        })
    );
    let page = directory(&g.state, album_filter(Some(Sort::NameAsc), 1), page.next).await?;
    assert_eq!(item_ids(&page)?, vec![trip_low]);
    assert_eq!(serde_json::to_value(&page.items[0])?["name"], "Trip");
    assert_eq!(
        page.next,
        Some(Cursor::DirectoryAlbumName {
            scope: Some("album".into()),
            namespace: None,
            sort: Some(Sort::NameAsc),
            key: "trip".into(),
            id: trip_low,
            site_key: 0,
        })
    );
    let page = directory(&g.state, album_filter(Some(Sort::NameAsc), 1), page.next).await?;
    assert_eq!(item_ids(&page)?, vec![trip_high]);
    assert!(page.next.is_none());

    let page = directory(&g.state, album_filter(Some(Sort::DateDesc), 1), None).await?;
    assert_eq!(item_ids(&page)?, vec![holiday]);
    assert_eq!(
        page.next,
        Some(Cursor::DirectoryAlbumDate {
            scope: Some("album".into()),
            namespace: None,
            sort: Sort::DateDesc,
            id: holiday,
            site_key: site,
        })
    );
    let page = directory(&g.state, album_filter(Some(Sort::DateDesc), 1), page.next).await?;
    assert_eq!(item_ids(&page)?, vec![trip_high]);
    assert_eq!(
        page.next,
        Some(Cursor::DirectoryAlbumDate {
            scope: Some("album".into()),
            namespace: None,
            sort: Sort::DateDesc,
            id: trip_high,
            site_key: 0,
        })
    );
    let page = directory(&g.state, album_filter(Some(Sort::DateDesc), 1), page.next).await?;
    assert_eq!(item_ids(&page)?, vec![trip_low]);
    assert!(page.next.is_none());

    let page = directory(&g.state, album_filter(Some(Sort::DateAsc), 1), None).await?;
    assert_eq!(item_ids(&page)?, vec![trip_low]);
    assert_eq!(
        page.next,
        Some(Cursor::DirectoryAlbumDate {
            scope: Some("album".into()),
            namespace: None,
            sort: Sort::DateAsc,
            id: trip_low,
            site_key: 0,
        })
    );
    let page = directory(&g.state, album_filter(Some(Sort::DateAsc), 1), page.next).await?;
    assert_eq!(item_ids(&page)?, vec![trip_high]);
    assert_eq!(
        page.next,
        Some(Cursor::DirectoryAlbumDate {
            scope: Some("album".into()),
            namespace: None,
            sort: Sort::DateAsc,
            id: trip_high,
            site_key: 0,
        })
    );
    let page = directory(&g.state, album_filter(Some(Sort::DateAsc), 1), page.next).await?;
    assert_eq!(item_ids(&page)?, vec![holiday]);
    assert_eq!(page.next, None);

    let ada = person(&g, "Ada").await?;
    let page = directory(
        &g.state,
        Filter {
            sort: Some(Sort::NameAsc),
            limit: Some(1),
            ..Filter::default()
        },
        None,
    )
    .await?;
    assert_eq!(item_ids(&page)?, vec![ada]);
    assert_eq!(serde_json::to_value(&page.items[0])?["name"], "Ada");
    assert_eq!(
        page.next,
        Some(Cursor::DirectoryAlbumName {
            scope: None,
            namespace: None,
            sort: Some(Sort::NameAsc),
            key: "ada".into(),
            id: ada,
            site_key: 0,
        })
    );
    Ok(())
}

#[sqlx::test]
async fn catalog_lists_reject_cursors_from_other_lists_or_orderings(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let site = create_tag(&g.state, "site", "Gallery Site").await?.id;
    let site_cursor = Cursor::SiteName {
        sort: Some(Sort::NameAsc),
        key: "gallery site".into(),
        id: site,
    };
    let with_cursor = |cursor: Cursor| Filter {
        cursor: Some(cursor_token(&cursor)),
        ..Filter::default()
    };
    assert_invalid(
        catalog_media(&g.state, with_cursor(site_cursor.clone())).await,
        "media",
    );
    assert_invalid(
        catalog_albums(&g.state, with_cursor(site_cursor)).await,
        "albums",
    );
    assert_invalid(
        catalog_sites(&g.state, with_cursor(Cursor::MediaDefault { id: 1 })).await,
        "sites",
    );
    assert_invalid(
        catalog_site_albums(&g.state, site, with_cursor(Cursor::MediaDefault { id: 1 })).await,
        "site albums",
    );
    assert_invalid(
        catalog_directory(&g.state, with_cursor(Cursor::MediaDefault { id: 1 })).await,
        "directory",
    );

    let date_cursor = Cursor::MediaDate {
        sort: Sort::DateAsc,
        key: 100,
        id: 1,
    };
    assert_invalid(
        catalog_media(
            &g.state,
            Filter {
                sort: Some(Sort::DateDesc),
                cursor: Some(cursor_token(&date_cursor)),
                ..Filter::default()
            },
        )
        .await,
        "media sort mismatch",
    );
    assert_invalid(
        catalog_media(
            &g.state,
            Filter {
                cursor: Some(cursor_token(&date_cursor)),
                ..Filter::default()
            },
        )
        .await,
        "media default ordering",
    );
    assert_invalid(
        catalog_media(
            &g.state,
            Filter {
                sort: Some(Sort::NameAsc),
                cursor: Some(cursor_token(&Cursor::MediaDefault { id: 1 })),
                ..Filter::default()
            },
        )
        .await,
        "media explicit sort with default cursor",
    );
    let default_site = Cursor::SiteName {
        sort: None,
        key: "Gallery Site".into(),
        id: site,
    };
    assert_invalid(
        catalog_sites(
            &g.state,
            Filter {
                sort: Some(Sort::NameAsc),
                cursor: Some(cursor_token(&default_site)),
                ..Filter::default()
            },
        )
        .await,
        "site default cursor with explicit sort",
    );
    assert_invalid(
        catalog_albums(
            &g.state,
            Filter {
                sort: Some(Sort::DateDesc),
                cursor: Some(cursor_token(&Cursor::AlbumsName {
                    sort: Sort::NameAsc,
                    key: "x".into(),
                    is_video: false,
                    id: 1,
                    site_key: 0,
                })),
                ..Filter::default()
            },
        )
        .await,
        "album sort mismatch",
    );
    let tag_cursor = Cursor::DirectoryTagName {
        scope: Some("person".into()),
        namespace: None,
        sort: Some(Sort::NameAsc),
        key: "ada".into(),
        id: 1,
    };
    assert_invalid(
        catalog_directory(
            &g.state,
            Filter {
                scope: Some("general".into()),
                sort: Some(Sort::NameAsc),
                cursor: Some(cursor_token(&tag_cursor)),
                ..Filter::default()
            },
        )
        .await,
        "directory tag scope mismatch",
    );
    assert_invalid(
        catalog_directory(
            &g.state,
            Filter {
                scope: Some("person".into()),
                namespace: Some("other".into()),
                sort: Some(Sort::NameAsc),
                cursor: Some(cursor_token(&tag_cursor)),
                ..Filter::default()
            },
        )
        .await,
        "directory namespace mismatch",
    );
    let album_cursor = Cursor::DirectoryAlbumName {
        scope: Some("album".into()),
        namespace: None,
        sort: Some(Sort::NameAsc),
        key: "trip".into(),
        id: 1,
        site_key: 0,
    };
    assert_invalid(
        catalog_directory(
            &g.state,
            Filter {
                sort: Some(Sort::NameAsc),
                cursor: Some(cursor_token(&album_cursor)),
                ..Filter::default()
            },
        )
        .await,
        "directory album scope mismatch",
    );
    assert_invalid(
        catalog_site_albums(
            &g.state,
            site,
            Filter {
                cursor: Some(cursor_token(&Cursor::SiteAlbumsDefault {
                    site: site + 1,
                    id: 1,
                })),
                ..Filter::default()
            },
        )
        .await,
        "site album scope mismatch",
    );

    // A cursor carries its own keys, so a deleted anchor row does not turn the
    // next page into an error.
    let page = catalog_media(
        &g.state,
        Filter {
            cursor: Some(cursor_token(&Cursor::MediaDefault { id: i64::MAX })),
            limit: Some(1),
            ..Filter::default()
        },
    )
    .await?;
    assert_eq!(item_ids(&page)?.len(), 1);
    Ok(())
}

#[sqlx::test]
async fn date_sorted_album_pages_skip_albums_with_only_unavailable_photos(
    db: PgPool,
) -> Result<()> {
    let g = Gallery::new(db).await?;
    let site = create_tag(&g.state, "site", "Gallery Site").await?.id;
    let photo = g.id("2.jpg").await?;
    let holiday = scoped_album(&g, "Holiday", site, &[photo]).await?;
    let ada_trip = album_path(&g, "Ada/Trip").await?;
    let ten = g.id("10.jpg").await?;
    let clip = g.id("clip.mp4").await?;
    let mut connection = g.state.db.acquire().await?;
    sqlx::query("SET gallery.defer_counters = 'on'")
        .execute(&mut *connection)
        .await?;
    sqlx::query("UPDATE media SET available=false WHERE id=ANY($1)")
        .bind(&[photo, ten][..])
        .execute(&mut *connection)
        .await?;

    // The deferred counter flush leaves positive image_count on both albums while
    // their date key subquery is already NULL.
    let page = albums(
        &g.state,
        Filter {
            sort: Some(Sort::DateDesc),
            limit: Some(10),
            ..Filter::default()
        },
        None,
    )
    .await?;
    let ids = item_ids(&page)?;
    assert!(!ids.contains(&holiday), "empty site album leaked: {ids:?}");
    assert!(!ids.contains(&ada_trip), "empty album leaked: {ids:?}");
    assert!(ids.contains(&clip), "standalone video missing: {ids:?}");

    let page = albums(
        &g.state,
        Filter {
            sort: Some(Sort::DateAsc),
            limit: Some(10),
            ..Filter::default()
        },
        None,
    )
    .await?;
    let ids = item_ids(&page)?;
    assert!(!ids.contains(&holiday), "empty site album leaked: {ids:?}");
    assert!(!ids.contains(&ada_trip), "empty album leaked: {ids:?}");

    let page = site_albums(
        &g.state,
        site,
        Filter {
            sort: Some(Sort::DateDesc),
            limit: Some(10),
            ..Filter::default()
        },
        None,
    )
    .await?;
    assert!(item_ids(&page)?.is_empty(), "empty site album leaked");

    sqlx::query("RESET gallery.defer_counters")
        .execute(&mut *connection)
        .await?;
    drop(connection);
    tick(&g.state).await?;
    assert_eq!(pending_count(&g.state.db).await?, 0);
    Ok(())
}
