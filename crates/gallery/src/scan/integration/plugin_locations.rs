use super::*;

#[sqlx::test]
async fn lua_fallback_handles_nested_directories_and_multiple_mounts(db: PgPool) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    let mountinfo = g.root.join("mountinfo");
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .mountinfo = Some(mountinfo.clone());
    let source = g.state.settings.source.clone();
    fs::create_dir_all(source.join("m1/Ada/Trip/Nested"))?;
    fs::write(source.join("m1/Ada/Trip/Nested/deep.jpg"), b"deep")?;
    fs::write(source.join("m1/root.jpg"), b"mounted root")?;
    fs::create_dir_all(source.join("m2/Ada/Trip"))?;
    fs::write(source.join("m2/Ada/Trip/second.jpg"), b"second")?;
    fs::write(source.join("m2/Ada/direct.jpg"), b"direct")?;
    fs::create_dir_all(source.join("m2/Sam/Trip"))?;
    fs::write(source.join("m2/Sam/Trip/same.jpg"), b"same")?;
    let mount = |name| {
        format!(
            "1 0 0:1 /{name} {}/{name} ro - ext4 /dev/example ro\n",
            source.display()
        )
    };
    fs::write(&mountinfo, format!("{}{}", mount("m1"), mount("m2")))?;
    install_tag_script(
        &mut g,
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.name=="deep.jpg" then return {"person::NestedPerson"} end
    if media.name=="second.jpg" then return {"album::MountAlbum"} end
    if media.name=="root.jpg" then return {"theme::Root"} end
    return {}
end}
"#,
    )?;
    assert_eq!(g.post("/api/setup", json!({})).await?.status(), 200);
    tick(&g.state).await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");

    assert_eq!(
        assignment_names(&g, "deep.jpg", "person").await?,
        ["NestedPerson"]
    );
    assert_eq!(assignment_names(&g, "deep.jpg", "album").await?, ["Trip"]);
    let deep_album = sqlx::query_scalar::<_, String>(
        "SELECT a.source_path FROM media_tags r JOIN media m ON m.id=r.media_id
         JOIN tags a ON a.id=r.tag_id AND a.namespace='album' WHERE m.name='deep.jpg'",
    )
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(deep_album, "m1/Ada/Trip");
    assert_eq!(assignment_names(&g, "second.jpg", "person").await?, ["Ada"]);
    assert_eq!(
        assignment_names(&g, "second.jpg", "album").await?,
        ["MountAlbum"]
    );
    assert_eq!(assignment_names(&g, "direct.jpg", "person").await?, ["Ada"]);
    assert!(
        assignment_names(&g, "direct.jpg", "album")
            .await?
            .is_empty()
    );
    assert_eq!(assignment_names(&g, "same.jpg", "person").await?, ["Sam"]);
    assert_eq!(assignment_names(&g, "same.jpg", "album").await?, ["Trip"]);
    assert_eq!(assignment_names(&g, "root.jpg", "theme").await?, ["Root"]);
    assert!(assignment_names(&g, "root.jpg", "person").await?.is_empty());
    assert!(assignment_names(&g, "root.jpg", "album").await?.is_empty());

    let paths = album_source_paths(&g, "Trip").await?;
    assert_eq!(
        paths,
        [Some("m1/Ada/Trip".into()), Some("m2/Sam/Trip".into())]
    );
    let mount_album = tag_id(&g, "album", "MountAlbum").await?.expect("album");
    let albums = g
        .get(&format!(
            "/api/albums?person={}",
            tag_id(&g, "person", "Ada").await?.expect("person")
        ))
        .await?;
    let ids: Vec<_> = albums["items"]
        .as_array()
        .expect("albums")
        .iter()
        .filter_map(|album| album["id"].as_i64())
        .collect();
    assert!(ids.contains(&mount_album));
    let nested_person = tag_id(&g, "person", "NestedPerson").await?.expect("person");
    let albums = g
        .get(&format!("/api/albums?person={nested_person}"))
        .await?;
    assert_eq!(albums["items"][0]["source_path"], "m1/Ada/Trip");
    Ok(())
}

#[sqlx::test]
async fn lua_root_and_person_directory_files_use_available_structure(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let source = g.state.settings.source.clone();
    fs::create_dir_all(source.join("Direct"))?;
    for file in ["direct.jpg", "album.jpg", "person.jpg"] {
        fs::write(source.join("Direct").join(file), b"photo")?;
    }
    for file in ["root-empty.jpg", "root-person.jpg", "root-album.jpg"] {
        fs::write(source.join(file), b"photo")?;
    }
    install_tag_script(
        &mut g,
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.name=="album.jpg" then return {"album::Solo"} end
    if media.name=="person.jpg" then return {"person::Other"} end
    if media.name=="root-person.jpg" then return {"person::RootP"} end
    if media.name=="root-album.jpg" then return {"album::RootA","theme::Root"} end
    return {}
end}
"#,
    )?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");

    assert_eq!(
        assignment_names(&g, "direct.jpg", "person").await?,
        ["Direct"]
    );
    assert!(
        assignment_names(&g, "direct.jpg", "album")
            .await?
            .is_empty()
    );
    assert_eq!(
        assignment_names(&g, "album.jpg", "person").await?,
        ["Direct"]
    );
    assert_eq!(assignment_names(&g, "album.jpg", "album").await?, ["Solo"]);
    assert_eq!(
        assignment_names(&g, "person.jpg", "person").await?,
        ["Other"]
    );
    assert!(
        assignment_names(&g, "person.jpg", "album")
            .await?
            .is_empty()
    );
    assert!(
        assignment_names(&g, "root-empty.jpg", "person")
            .await?
            .is_empty()
    );
    assert!(
        assignment_names(&g, "root-empty.jpg", "album")
            .await?
            .is_empty()
    );
    assert_eq!(
        assignment_names(&g, "root-person.jpg", "person").await?,
        ["RootP"]
    );
    assert_eq!(
        assignment_names(&g, "root-album.jpg", "album").await?,
        ["RootA"]
    );
    assert_eq!(
        assignment_names(&g, "root-album.jpg", "theme").await?,
        ["Root"]
    );

    let direct = tag_id(&g, "person", "Direct").await?.expect("person");
    let direct_media = g.get(&format!("/api/media?person={direct}")).await?;
    let mut names: Vec<_> = direct_media["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["name"].as_str().expect("name"))
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["album.jpg", "direct.jpg"]);
    let solo = tag_id(&g, "album", "Solo").await?.expect("album");
    assert_eq!(
        g.get(&format!("/api/albums?person={direct}")).await?["items"][0]["id"],
        solo
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM tags WHERE source_path='Direct/Album'")
            .fetch_one(&g.state.db)
            .await?,
        0
    );
    let root_album = tag_id(&g, "album", "RootA").await?.expect("album");
    let page = g.get(&format!("/api/media?gallery={root_album}")).await?;
    assert_eq!(page["items"][0]["name"], "root-album.jpg");
    Ok(())
}

#[sqlx::test]
async fn lua_plugins_preserve_existing_manual_assignments(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let existing = g.id("2.jpg").await?;
    let manual_person = catalog::create_person(&g.state, "Manual Person").await?.id;
    let manual_tag = catalog::create_tag(&g.state, "theme", "Manual").await?.id;
    assert_eq!(
        g.post(
            &format!("/api/asset/{existing}/label"),
            json!({"person_id":manual_person,"tag_id":manual_tag})
        )
        .await?
        .status(),
        200
    );
    let album = g.album().await?;
    let album_guest = catalog::create_person(&g.state, "Album Guest").await?.id;
    assert_eq!(
        g.post(
            &format!("/api/album/{album}/label"),
            json!({"person_id":album_guest,"tag":"theme::Album Manual"})
        )
        .await?
        .status(),
        200
    );
    let source = g.state.settings.source.clone();
    fs::write(source.join("Ada/Trip/plugin.jpg"), b"plugin photo")?;
    install_tag_script(
        &mut g,
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.name=="plugin.jpg" then
        return {"person::Visitor","album::PluginTrip","theme::PluginTag"}
    end
    return {}
end}
"#,
    )?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");

    let labels = g.get(&format!("/api/asset/{existing}/label")).await?;
    let people: Vec<_> = labels["people"]
        .as_array()
        .expect("people")
        .iter()
        .map(|person| person["id"].as_i64().expect("id"))
        .collect();
    assert!(people.contains(&manual_person));
    assert!(
        labels["tags"]
            .as_array()
            .expect("tags")
            .iter()
            .any(|tag| tag["id"].as_i64() == Some(manual_tag))
    );
    let album_labels = g.get(&format!("/api/album/{album}/label")).await?;
    let album_people: Vec<_> = album_labels["people"]
        .as_array()
        .expect("people")
        .iter()
        .map(|person| person["id"].as_i64().expect("id"))
        .collect();
    assert!(album_people.contains(&album_guest));
    assert!(
        album_labels["tags"]
            .as_array()
            .expect("tags")
            .iter()
            .any(|tag| tag["name"] == "Album Manual")
    );

    let plugin_media = g.id("plugin.jpg").await?;
    assert_eq!(
        assignment_names(&g, "plugin.jpg", "person").await?,
        ["Visitor"]
    );
    assert_eq!(
        assignment_names(&g, "plugin.jpg", "album").await?,
        ["PluginTrip"]
    );
    assert_eq!(
        assignment_names(&g, "plugin.jpg", "theme").await?,
        ["PluginTag"]
    );
    let labels = g.get(&format!("/api/asset/{plugin_media}/label")).await?;
    assert!(labels["inferred_person"].is_null());
    let visitor = tag_id(&g, "person", "Visitor").await?.expect("person");
    assert_eq!(
        g.post(
            &format!("/api/asset/{plugin_media}/label"),
            json!({"person_id":visitor,"remove":true})
        )
        .await?
        .status(),
        200
    );
    g.rescan().await?;
    assert!(
        assignment_names(&g, "plugin.jpg", "person")
            .await?
            .is_empty()
    );
    assert_eq!(
        assignment_names(&g, "plugin.jpg", "album").await?,
        ["PluginTrip"]
    );
    Ok(())
}
