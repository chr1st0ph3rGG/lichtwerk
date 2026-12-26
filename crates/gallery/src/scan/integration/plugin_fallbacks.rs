use super::*;

#[sqlx::test]
async fn lua_namespace_fallback_matrix_is_evaluated_per_media(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let source = g.state.settings.source.clone();
    fs::create_dir_all(source.join("NoPlugins/Album"))?;
    fs::write(source.join("NoPlugins/Album/no.jpg"), b"no plugins")?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    assert_eq!(
        assignment_names(&g, "no.jpg", "person").await?,
        ["NoPlugins"]
    );
    assert_eq!(assignment_names(&g, "no.jpg", "album").await?, ["Album"]);
    assert_eq!(
        album_source_paths(&g, "Album").await?,
        [Some("NoPlugins/Album".into())]
    );

    for folder in [
        "Empty",
        "CustomOnly",
        "PersonOnly",
        "AlbumOnly",
        "Both",
        "PersonCustom",
        "AlbumCustom",
        "All",
        "Multiple",
    ] {
        fs::create_dir_all(source.join(folder).join("Album"))?;
    }
    for (folder, file) in [
        ("Empty", "empty.jpg"),
        ("CustomOnly", "custom.jpg"),
        ("PersonOnly", "person.jpg"),
        ("AlbumOnly", "album.jpg"),
        ("Both", "both.jpg"),
        ("PersonCustom", "person-custom.jpg"),
        ("AlbumCustom", "album-custom.jpg"),
        ("All", "all.jpg"),
        ("Multiple", "multiple.jpg"),
    ] {
        fs::write(source.join(folder).join("Album").join(file), b"photo")?;
    }
    install_tag_script(
        &mut g,
        r#"
return {api_version=1,tags_for_media=function(media)
    local n=media.name
    if n=="custom.jpg" then return {"theme::Only"} end
    if n=="person.jpg" then return {"person::PluginPerson"} end
    if n=="album.jpg" then return {"album::PluginAlbum"} end
    if n=="both.jpg" then return {"person::BothPerson","album::BothAlbum"} end
    if n=="person-custom.jpg" then return {"person::CustomPerson","theme::Share"} end
    if n=="album-custom.jpg" then return {"album::CustomAlbum","theme::Share"} end
    if n=="all.jpg" then return {"person::AllPerson","album::AllAlbum","theme::Share"} end
    if n=="multiple.jpg" then return {"person::One","person::Two","album::First","album::Second"} end
    return {}
end}
"#,
    )?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");

    let cases = [
        (
            "empty.jpg",
            "Empty",
            &["Empty"][..],
            &["Album"][..],
            &[][..],
        ),
        (
            "custom.jpg",
            "CustomOnly",
            &["CustomOnly"],
            &["Album"],
            &["Only"],
        ),
        (
            "person.jpg",
            "PersonOnly",
            &["PluginPerson"],
            &["Album"],
            &[],
        ),
        (
            "album.jpg",
            "AlbumOnly",
            &["AlbumOnly"],
            &["PluginAlbum"],
            &[],
        ),
        ("both.jpg", "Both", &["BothPerson"], &["BothAlbum"], &[]),
        (
            "person-custom.jpg",
            "PersonCustom",
            &["CustomPerson"],
            &["Album"],
            &["Share"],
        ),
        (
            "album-custom.jpg",
            "AlbumCustom",
            &["AlbumCustom"],
            &["CustomAlbum"],
            &["Share"],
        ),
        ("all.jpg", "All", &["AllPerson"], &["AllAlbum"], &["Share"]),
        (
            "multiple.jpg",
            "Multiple",
            &["One", "Two"],
            &["First", "Second"],
            &[],
        ),
    ];
    for (file, folder, people, albums, tags) in cases {
        let id = g.id(file).await?;
        let labels = g.get(&format!("/api/asset/{id}/label")).await?;
        assert_eq!(
            assignment_names(&g, file, "person").await?,
            people,
            "{file}"
        );
        assert_eq!(assignment_names(&g, file, "album").await?, albums, "{file}");
        assert_eq!(assignment_names(&g, file, "theme").await?, tags, "{file}");
        let built_in_person = !people.iter().any(|name| *name != folder);
        if built_in_person {
            assert_eq!(labels["inferred_person"]["name"], folder, "{file}");
        } else {
            assert!(labels["inferred_person"].is_null(), "{file}");
        }
    }
    assert_eq!(
        album_source_paths(&g, "Album").await?,
        [
            Some("CustomOnly/Album".into()),
            Some("Empty/Album".into()),
            Some("NoPlugins/Album".into()),
            Some("PersonCustom/Album".into()),
            Some("PersonOnly/Album".into()),
        ]
    );
    for suppressed_person in ["PersonOnly", "Both", "PersonCustom", "All", "Multiple"] {
        assert_eq!(
            tag_id(&g, "person", suppressed_person).await?,
            None,
            "{suppressed_person}"
        );
    }
    for suppressed_album in [
        "AlbumOnly/Album",
        "Both/Album",
        "AlbumCustom/Album",
        "All/Album",
        "Multiple/Album",
    ] {
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM tags WHERE source_path=$1")
            .bind(suppressed_album)
            .fetch_one(&g.state.db)
            .await?;
        assert_eq!(count, 0, "{suppressed_album}");
    }
    for fixture_album in [
        "Empty/Album",
        "CustomOnly/Album",
        "PersonOnly/Album",
        "PersonCustom/Album",
    ] {
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM tags WHERE source_path=$1")
            .bind(fixture_album)
            .fetch_one(&g.state.db)
            .await?;
        assert_eq!(count, 1, "{fixture_album}");
    }
    for plugin_album in [
        "PluginAlbum",
        "BothAlbum",
        "CustomAlbum",
        "AllAlbum",
        "First",
        "Second",
    ] {
        assert!(
            !album_source_paths(&g, plugin_album)
                .await?
                .iter()
                .any(Option::is_some),
            "{plugin_album}"
        );
    }

    let plugin_person = tag_id(&g, "person", "PluginPerson").await?.expect("person");
    let page = g.get(&format!("/api/media?person={plugin_person}")).await?;
    assert_eq!(page["items"].as_array().expect("items").len(), 1);
    assert_eq!(page["items"][0]["name"], "person.jpg");
    let albums = g
        .get(&format!("/api/albums?person={plugin_person}"))
        .await?;
    assert_eq!(albums["items"][0]["name"], "Album");
    assert_eq!(albums["items"][0]["source_path"], "PersonOnly/Album");

    let album_person = tag_id(&g, "person", "AlbumOnly").await?.expect("person");
    let albums = g.get(&format!("/api/albums?person={album_person}")).await?;
    assert_eq!(albums["items"][0]["name"], "PluginAlbum");
    assert!(albums["items"][0]["source_path"].is_null());
    let person_option = g.get("/api/tags?scope=person&q=AlbumOnly").await?;
    assert_eq!(person_option["items"][0]["album_count"], 1);

    let custom_person = tag_id(&g, "person", "CustomPerson").await?.expect("person");
    assert_eq!(
        g.get(&format!("/api/albums?person={custom_person}"))
            .await?["items"][0]["source_path"],
        "PersonCustom/Album"
    );
    let album_custom_person = tag_id(&g, "person", "AlbumCustom").await?.expect("person");
    assert_eq!(
        g.get(&format!("/api/albums?person={album_custom_person}"))
            .await?["items"][0]["name"],
        "CustomAlbum"
    );

    for person in ["One", "Two"] {
        let id = tag_id(&g, "person", person).await?.expect("person");
        let media = g.get(&format!("/api/media?person={id}")).await?;
        assert_eq!(media["items"].as_array().expect("items").len(), 1);
        assert_eq!(media["items"][0]["name"], "multiple.jpg");
        let person_albums = g.get(&format!("/api/albums?person={id}")).await?;
        let mut names: Vec<_> = person_albums["items"]
            .as_array()
            .expect("albums")
            .iter()
            .map(|album| album["name"].as_str().expect("album name"))
            .collect();
        names.sort_unstable();
        assert_eq!(names, ["First", "Second"]);
    }
    for album in ["First", "Second"] {
        let id = tag_id(&g, "album", album).await?.expect("album");
        let media = g.get(&format!("/api/media?album={id}")).await?;
        assert_eq!(media["items"][0]["name"], "multiple.jpg");
        let gallery = g.get(&format!("/api/media?gallery={id}")).await?;
        assert_eq!(gallery["items"][0]["name"], "multiple.jpg");
        let multiple = g.id("multiple.jpg").await?;
        assert_eq!(
            tag_media::automatic_cover(&g.state, id).await?,
            Some((multiple, 1))
        );
    }
    let one_id = tag_id(&g, "person", "One").await?.expect("person");
    assert!(
        tag_media::automatic_cover(&g.state, one_id)
            .await?
            .is_some()
    );
    Ok(())
}

#[sqlx::test]
async fn lua_plugins_accumulate_in_order_and_deduplicate_tags(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let source = g.state.settings.source.clone();
    fs::create_dir_all(source.join("Order/Album"))?;
    for file in ["one.jpg", "two.jpg", "three.jpg", "four.jpg"] {
        fs::write(source.join("Order/Album").join(file), b"photo")?;
    }
    fs::write(
        g.root.join("first.lua"),
        r#"
return {api_version=1,tags_for_media=function(media)
    local n=media.name
    if n=="two.jpg" then return {"person::Earlier"} end
    if n=="three.jpg" then return {"person::FromFirst","theme::Earlier"} end
    if n=="four.jpg" then return {"theme::Dup","person::Shared"} end
    return {}
end}
"#,
    )?;
    fs::write(
        g.root.join("second.lua"),
        r#"
return {api_version=1,tags_for_media=function(media)
    local n=media.name
    if n=="one.jpg" then return {"person::Later","theme::OnlyLater"} end
    if n=="two.jpg" then return {"album::LaterAlbum"} end
    if n=="three.jpg" then
        for _,tag in ipairs(media.tags) do
            if tag=="person::FromFirst" then return {"album::FromSecond"} end
        end
    end
    if n=="four.jpg" then return {"Theme::dup","person::shared","theme::Extra"} end
    return {}
end}
"#,
    )?;
    install_plugin_config(&mut g, &["first.lua", "second.lua"])?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");

    assert_eq!(assignment_names(&g, "one.jpg", "person").await?, ["Later"]);
    assert_eq!(assignment_names(&g, "one.jpg", "album").await?, ["Album"]);
    assert_eq!(
        assignment_names(&g, "one.jpg", "theme").await?,
        ["OnlyLater"]
    );
    assert_eq!(
        assignment_names(&g, "two.jpg", "person").await?,
        ["Earlier"]
    );
    assert_eq!(
        assignment_names(&g, "two.jpg", "album").await?,
        ["LaterAlbum"]
    );
    assert_eq!(
        assignment_names(&g, "three.jpg", "person").await?,
        ["FromFirst"]
    );
    assert_eq!(
        assignment_names(&g, "three.jpg", "album").await?,
        ["FromSecond"]
    );
    assert_eq!(
        assignment_names(&g, "three.jpg", "theme").await?,
        ["Earlier"]
    );
    assert_eq!(
        assignment_names(&g, "four.jpg", "person").await?,
        ["Shared"]
    );
    assert_eq!(assignment_names(&g, "four.jpg", "album").await?, ["Album"]);
    let four_tags = assignment_names(&g, "four.jpg", "theme").await?;
    assert_eq!(four_tags.len(), 2, "{four_tags:?}");
    assert!(four_tags.contains(&"Extra".into()));
    assert_eq!(
        four_tags
            .iter()
            .filter(|tag| tag.eq_ignore_ascii_case("dup"))
            .count(),
        1
    );
    assert_eq!(tag_id(&g, "person", "Order").await?, None);
    let later = tag_id(&g, "person", "Later").await?.expect("person");
    assert_eq!(
        g.get(&format!("/api/albums?person={later}")).await?["items"][0]["source_path"],
        "Order/Album"
    );
    let earlier = tag_id(&g, "person", "Earlier").await?.expect("person");
    assert_eq!(
        g.get(&format!("/api/albums?person={earlier}")).await?["items"][0]["name"],
        "LaterAlbum"
    );
    let built_in_album =
        sqlx::query_scalar::<_, i64>("SELECT id FROM tags WHERE source_path='Order/Album'")
            .fetch_one(&g.state.db)
            .await?;
    let assigned = g.get(&format!("/api/media?album={built_in_album}")).await?;
    let names: Vec<_> = assigned["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["name"].as_str().expect("name"))
        .collect();
    assert_eq!(names, ["four.jpg", "one.jpg"]);
    Ok(())
}

#[sqlx::test]
async fn lua_mixed_fallbacks_in_one_batch_keep_relationships_separate(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let source = g.state.settings.source.clone();
    fs::create_dir_all(source.join("Mixed/Album"))?;
    for file in ["a.jpg", "b.jpg", "c.jpg", "d.jpg"] {
        fs::write(source.join("Mixed/Album").join(file), b"photo")?;
    }
    install_tag_script(
        &mut g,
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.name=="a.jpg" then return {"person::Visitor","theme::Custom"} end
    if media.name=="b.jpg" then return {"album::Public"} end
    if media.name=="d.jpg" then return {"person::Guest","album::Special"} end
    return {}
end}
"#,
    )?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");

    assert_eq!(assignment_names(&g, "a.jpg", "person").await?, ["Visitor"]);
    assert_eq!(assignment_names(&g, "a.jpg", "album").await?, ["Album"]);
    assert_eq!(assignment_names(&g, "a.jpg", "theme").await?, ["Custom"]);
    assert_eq!(assignment_names(&g, "b.jpg", "person").await?, ["Mixed"]);
    assert_eq!(assignment_names(&g, "b.jpg", "album").await?, ["Public"]);
    assert_eq!(assignment_names(&g, "c.jpg", "person").await?, ["Mixed"]);
    assert_eq!(assignment_names(&g, "c.jpg", "album").await?, ["Album"]);
    assert_eq!(assignment_names(&g, "d.jpg", "person").await?, ["Guest"]);
    assert_eq!(assignment_names(&g, "d.jpg", "album").await?, ["Special"]);

    let mixed = tag_id(&g, "person", "Mixed").await?.expect("person");
    let visitor = tag_id(&g, "person", "Visitor").await?.expect("person");
    let guest = tag_id(&g, "person", "Guest").await?.expect("person");
    let built_in_album =
        sqlx::query_scalar::<_, i64>("SELECT id FROM tags WHERE source_path='Mixed/Album'")
            .fetch_one(&g.state.db)
            .await?;
    let public = tag_id(&g, "album", "Public").await?.expect("album");
    let special = tag_id(&g, "album", "Special").await?.expect("album");

    let album_for = |person: i64| {
        let g = &g;
        async move {
            let page = g.get(&format!("/api/albums?person={person}")).await?;
            let mut ids: Vec<i64> = page["items"]
                .as_array()
                .expect("albums")
                .iter()
                .filter_map(|album| album["id"].as_i64())
                .collect();
            ids.sort_unstable();
            Ok::<_, anyhow::Error>(ids)
        }
    };
    let mut mixed_albums = album_for(mixed).await?;
    let mut expected_mixed = vec![built_in_album, public];
    expected_mixed.sort_unstable();
    mixed_albums.retain(|id| *id == built_in_album || *id == public);
    assert_eq!(mixed_albums, expected_mixed);
    assert_eq!(album_for(visitor).await?, [built_in_album]);
    assert_eq!(album_for(guest).await?, [special]);

    let album_media = g.get(&format!("/api/media?album={built_in_album}")).await?;
    let names: Vec<_> = album_media["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["name"].as_str().expect("name"))
        .collect();
    assert_eq!(names, ["a.jpg", "c.jpg"]);
    for (file, expected_people, expected_inferred) in [
        ("a.jpg", vec!["Visitor"], None),
        ("b.jpg", vec![], Some("Mixed")),
        ("c.jpg", vec![], Some("Mixed")),
        ("d.jpg", vec!["Guest"], None),
    ] {
        let id = g.id(file).await?;
        let labels = g.get(&format!("/api/asset/{id}/label")).await?;
        let people: Vec<_> = labels["people"]
            .as_array()
            .expect("people")
            .iter()
            .map(|person| person["name"].as_str().expect("name"))
            .collect();
        assert_eq!(people, expected_people, "{file}");
        assert_eq!(
            labels["inferred_person"]["name"].as_str(),
            expected_inferred,
            "{file}"
        );
    }
    let counts = g.get("/api/tags?scope=person&q=Mixed").await?;
    assert_eq!(counts["items"][0]["album_count"], 2);
    let counts = g.get("/api/tags?scope=person&q=Visitor").await?;
    assert_eq!(counts["items"][0]["album_count"], 1);
    Ok(())
}
