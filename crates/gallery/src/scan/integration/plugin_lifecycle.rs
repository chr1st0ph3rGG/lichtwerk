use super::*;

#[sqlx::test]
async fn failing_lua_scripts_do_not_reconcile_missing_files(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    fs::remove_file(g.state.settings.source.join("Ada/clip.mp4"))?;
    fs::write(g.state.settings.source.join("new.jpg"), b"new photo")?;
    for (script, message) in [
        ("this is not Lua", "Could not load Lua tag script"),
        ("return {api_version=2}", "Unsupported Lua tag API version"),
        ("return {api_version=1}", "must export tags_for_media"),
        (
            "return {api_version=1,tags_for_media=function() return {false} end}",
            "tags must be strings",
        ),
        (
            "return {api_version=1,tags_for_media=function() return {'person::'} end}",
            "invalid tag name",
        ),
        (
            "return {api_version=1,tags_for_media=function() return {named='Tag'} end}",
            "dense array",
        ),
        (
            "return {api_version=1,tags_for_media=function() local t={} for i=1,33 do t[i]='a' end return t end}",
            "more than 32 tags",
        ),
        (
            "return {api_version=1,tags_for_media=function() while true do end end}",
            "instruction limit",
        ),
        (
            "return {api_version=1,tags_for_media=function() return {{name='theme::Bad',image=''}} end}",
            "relative image path",
        ),
        (
            "return {api_version=1,tags_for_media=function() return {{name='theme::Bad',description=42}} end}",
            "description must be a string",
        ),
    ] {
        install_tag_script(&mut g, script)?;
        g.rescan().await?;
        let status = g.get("/api/status").await?;
        assert_eq!(status["state"], "failed", "{status}");
        assert!(
            status["error"]
                .as_str()
                .is_some_and(|error| error.contains(message)),
            "{status}"
        );
        assert_eq!(
            g.get("/api/media?kind=video").await?["items"][0]["name"],
            "clip.mp4"
        );
    }
    Ok(())
}

#[sqlx::test]
async fn lua_plugin_runtime_errors_fail_the_scan_without_reconciliation(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let source = g.state.settings.source.clone();
    fs::create_dir_all(source.join("Errors/Album"))?;
    fs::write(source.join("Errors/Album/new.jpg"), b"new photo")?;
    fs::remove_file(source.join("Ada/clip.mp4"))?;
    install_tag_script(
        &mut g,
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.name=="new.jpg" then error("plugin execution failed") end
    return {}
end}
"#,
    )?;
    g.rescan().await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "failed", "{status}");
    assert!(
        status["error"]
            .as_str()
            .is_some_and(|error| error.contains("plugin execution failed")),
        "{status}"
    );
    assert_eq!(
        g.get("/api/media?kind=video").await?["items"][0]["name"],
        "clip.mp4"
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM media WHERE name='new.jpg'")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(count, 0);
    Ok(())
}

#[sqlx::test]
async fn lua_rebuild_applies_namespace_fallback_and_imports_empty_results(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let old_id = g.id("2.jpg").await?;
    install_tag_script(
        &mut g,
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.name=="10.jpg" then return {"person::RebuildP","album::RebuildA","site::RebuildSite"} end
    if media.name=="50%_off.jpg" then return {"person::RebuildOnly","site::RebuildSite"} end
    if media.name=="clip.mp4" then return {"theme::Video","site::VideoSite"} end
    return {}
end}
"#,
    )?;
    let request = json!({"confirmed":true,"confirmation":"REBUILD"});
    assert_eq!(g.post("/api/scan/rebuild", request).await?.status(), 200);
    tick(&g.state).await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "done", "{status}");
    assert_eq!(status["rebuild"], true);
    assert_ne!(g.id("2.jpg").await?, old_id);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM media")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(count, 4);
    assert_eq!(assignment_names(&g, "2.jpg", "person").await?, ["Ada"]);
    assert_eq!(assignment_names(&g, "2.jpg", "album").await?, ["Trip"]);
    assert_eq!(
        assignment_names(&g, "10.jpg", "person").await?,
        ["RebuildP"]
    );
    assert_eq!(assignment_names(&g, "10.jpg", "album").await?, ["RebuildA"]);
    assert_eq!(
        assignment_names(&g, "50%_off.jpg", "person").await?,
        ["RebuildOnly"]
    );
    assert_eq!(
        assignment_names(&g, "50%_off.jpg", "album").await?,
        ["Trip"]
    );
    assert_eq!(assignment_names(&g, "clip.mp4", "person").await?, ["Ada"]);
    assert_eq!(assignment_names(&g, "clip.mp4", "theme").await?, ["Video"]);
    assert!(assignment_names(&g, "clip.mp4", "album").await?.is_empty());
    assert_eq!(tag_id(&g, "person", "Sam").await?, None);
    assert_eq!(
        album_source_paths(&g, "Trip").await?,
        [Some("Ada/Trip".into()), Some("Sam/Trip".into())]
    );
    let rebuild_person = tag_id(&g, "person", "RebuildP").await?.expect("person");
    let albums = g
        .get(&format!("/api/albums?person={rebuild_person}"))
        .await?;
    assert_eq!(albums["items"][0]["name"], "RebuildA");
    let rebuild_only = tag_id(&g, "person", "RebuildOnly").await?.expect("person");
    assert_eq!(
        g.get(&format!("/api/albums?person={rebuild_only}")).await?["items"][0]["source_path"],
        "Sam/Trip"
    );
    let rebuild_site = tag_id(&g, "site", "RebuildSite").await?.expect("site");
    let video_site = tag_id(&g, "site", "VideoSite").await?.expect("site");
    let sites = g.get("/api/sites").await?;
    let sites = sites["items"].as_array().expect("sites");
    let album_count = |id: i64| {
        sites
            .iter()
            .find(|site| site["id"] == id)
            .expect("site entry")["album_count"]
            .as_i64()
            .expect("album count")
    };
    assert_eq!(album_count(rebuild_site), 2);
    assert_eq!(album_count(video_site), 0);
    Ok(())
}

#[sqlx::test]
async fn lua_plugin_assignments_survive_source_outage_and_recovery(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let source = g.state.settings.source.clone();
    fs::create_dir_all(source.join("Outage/Album"))?;
    fs::write(source.join("Outage/Album/plugin.jpg"), b"plugin photo")?;
    install_tag_script(
        &mut g,
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.name=="plugin.jpg" then return {"person::OutageP","album::OutageA"} end
    return {}
end}
"#,
    )?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    let id = g.id("plugin.jpg").await?;
    assert_eq!(
        assignment_names(&g, "plugin.jpg", "person").await?,
        ["OutageP"]
    );
    assert_eq!(
        assignment_names(&g, "plugin.jpg", "album").await?,
        ["OutageA"]
    );
    let offline = g.root.join("offline");
    fs::rename(&source, &offline)?;
    fs::create_dir(&source)?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "failed");
    assert_eq!(g.get("/api/status").await?["source_online"], false);
    assert_eq!(g.id("plugin.jpg").await?, id);
    assert_eq!(
        assignment_names(&g, "plugin.jpg", "person").await?,
        ["OutageP"]
    );
    assert_eq!(
        assignment_names(&g, "plugin.jpg", "album").await?,
        ["OutageA"]
    );
    fs::remove_dir(&source)?;
    fs::rename(&offline, &source)?;
    fs::write(source.join("Outage/Album/fallback.jpg"), b"fallback photo")?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    assert_eq!(g.id("plugin.jpg").await?, id);
    assert_eq!(
        assignment_names(&g, "fallback.jpg", "person").await?,
        ["Outage"]
    );
    assert_eq!(
        assignment_names(&g, "fallback.jpg", "album").await?,
        ["Album"]
    );
    let outage_person = tag_id(&g, "person", "OutageP").await?.expect("person");
    let albums = g
        .get(&format!("/api/albums?person={outage_person}"))
        .await?;
    assert_eq!(albums["items"][0]["name"], "OutageA");
    Ok(())
}

#[sqlx::test]
async fn default_mode_keeps_folder_classification_for_empty_plugin_results(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    set_plugins_only(&mut g, false)?;
    install_tag_script(
        &mut g,
        "return {api_version=1,tags_for_media=function() return {} end}",
    )?;
    g.first_scan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    assert_eq!(assignment_names(&g, "2.jpg", "person").await?, ["Ada"]);
    assert_eq!(assignment_names(&g, "2.jpg", "album").await?, ["Trip"]);
    assert_eq!(assignment_names(&g, "clip.mp4", "person").await?, ["Ada"]);
    assert!(assignment_names(&g, "clip.mp4", "album").await?.is_empty());
    Ok(())
}

#[sqlx::test]
async fn plugins_only_without_plugins_imports_unassigned_across_scans_and_rebuild(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    set_plugins_only(&mut g, true)?;
    g.first_scan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    let media_count = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM media")
            .fetch_one(&g.state.db)
            .await
    };
    let assignment_count = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM media_tags")
            .fetch_one(&g.state.db)
            .await
    };
    assert_eq!(media_count().await?, 4);
    assert_eq!(assignment_count().await?, 0);
    assert_eq!(
        assignment_names(&g, "2.jpg", "person").await?,
        Vec::<String>::new()
    );
    assert_eq!(
        assignment_names(&g, "2.jpg", "album").await?,
        Vec::<String>::new()
    );
    assert_eq!(
        assignment_names(&g, "clip.mp4", "site").await?,
        Vec::<String>::new()
    );

    let source = g.state.settings.source.clone();
    fs::write(source.join("Ada/Trip/scheduled.jpg"), b"scheduled photo")?;
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .scan_interval = Duration::from_secs(1);
    sqlx::query("UPDATE scans SET finished_at=now()-interval '5 seconds'")
        .execute(&g.state.db)
        .await?;
    tick(&g.state).await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    assert_eq!(media_count().await?, 5);
    assert_eq!(assignment_count().await?, 0);
    assert_eq!(
        assignment_names(&g, "scheduled.jpg", "album").await?,
        Vec::<String>::new()
    );

    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .scan_interval = Duration::ZERO;
    fs::write(source.join("Sam/Trip/manual.jpg"), b"manual photo")?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    assert_eq!(media_count().await?, 6);
    assert_eq!(assignment_count().await?, 0);
    assert_eq!(
        assignment_names(&g, "manual.jpg", "person").await?,
        Vec::<String>::new()
    );

    let old_id = g.id("2.jpg").await?;
    let request = json!({"confirmed":true,"confirmation":"REBUILD"});
    assert_eq!(g.post("/api/scan/rebuild", request).await?.status(), 200);
    tick(&g.state).await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "done", "{status}");
    assert_eq!(status["rebuild"], true);
    assert_ne!(g.id("2.jpg").await?, old_id);
    assert_eq!(media_count().await?, 6);
    assert_eq!(assignment_count().await?, 0);
    let labels = g
        .get(&format!("/api/asset/{}/label", g.id("2.jpg").await?))
        .await?;
    assert!(labels["inferred_person"].is_null());
    assert!(labels["tags"].as_array().expect("tags").is_empty());
    Ok(())
}

#[sqlx::test]
async fn plugins_only_uses_multiple_plugins_in_order_and_keeps_manual_assignments(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    set_plugins_only(&mut g, true)?;
    fs::write(
        g.root.join("first.lua"),
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.name == "2.jpg" then return {"person::First", "theme::Ordered"} end
    if media.name == "10.jpg" then return {"album::PluginAlbum"} end
    if media.name == "fresh.jpg" then return {"theme::Fresh"} end
    return {}
end}
"#,
    )?;
    fs::write(
        g.root.join("second.lua"),
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.name == "2.jpg" then
        for _, tag in ipairs(media.tags) do
            if tag == "theme::Ordered" then
                return {"person::Second", "rank::FromPlugin"}
            end
        end
    end
    if media.name == "clip.mp4" then return {"theme::Video"} end
    return {}
end}
"#,
    )?;
    install_plugin_config(&mut g, &["first.lua", "second.lua"])?;
    g.first_scan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM media")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(count, 4);

    assert_eq!(
        assignment_names(&g, "2.jpg", "person").await?,
        ["First", "Second"]
    );
    assert_eq!(assignment_names(&g, "2.jpg", "theme").await?, ["Ordered"]);
    assert_eq!(assignment_names(&g, "2.jpg", "rank").await?, ["FromPlugin"]);
    assert!(assignment_names(&g, "2.jpg", "album").await?.is_empty());
    assert_eq!(
        assignment_names(&g, "10.jpg", "album").await?,
        ["PluginAlbum"]
    );
    assert!(assignment_names(&g, "10.jpg", "person").await?.is_empty());
    assert_eq!(assignment_names(&g, "clip.mp4", "theme").await?, ["Video"]);
    assert!(assignment_names(&g, "clip.mp4", "person").await?.is_empty());
    assert!(
        assignment_names(&g, "50%_off.jpg", "person")
            .await?
            .is_empty()
    );
    assert!(
        assignment_names(&g, "50%_off.jpg", "theme")
            .await?
            .is_empty()
    );
    let empty = g.id("50%_off.jpg").await?;
    let labels = g.get(&format!("/api/asset/{empty}/label")).await?;
    assert!(labels["inferred_person"].is_null());
    assert!(labels["tags"].as_array().expect("tags").is_empty());
    for (namespace, name) in [("person", "Ada"), ("person", "Sam"), ("album", "Trip")] {
        assert_eq!(
            tag_id(&g, namespace, name).await?,
            None,
            "{namespace}::{name}"
        );
    }
    assert!(album_source_paths(&g, "Trip").await?.is_empty());

    let media = g.id("2.jpg").await?;
    let manual_person = catalog::create_person(&g.state, "Manual Person").await?.id;
    let manual_tag = catalog::create_tag(&g.state, "theme", "Manual").await?.id;
    assert_eq!(
        g.post(
            &format!("/api/asset/{media}/label"),
            json!({"person_id":manual_person,"tag_id":manual_tag})
        )
        .await?
        .status(),
        200
    );
    assert_eq!(
        g.post(
            &format!("/api/asset/{media}/label"),
            json!({"tag":"album::Manual Album"})
        )
        .await?
        .status(),
        200
    );
    let source = g.state.settings.source.clone();
    fs::write(source.join("Ada/Trip/fresh.jpg"), b"fresh photo")?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    assert_eq!(
        assignment_names(&g, "2.jpg", "person").await?,
        ["First", "Manual Person", "Second"]
    );
    assert_eq!(
        assignment_names(&g, "2.jpg", "theme").await?,
        ["Manual", "Ordered"]
    );
    assert_eq!(
        assignment_names(&g, "2.jpg", "album").await?,
        ["Manual Album"]
    );
    assert_eq!(assignment_names(&g, "fresh.jpg", "theme").await?, ["Fresh"]);
    assert!(
        assignment_names(&g, "fresh.jpg", "person")
            .await?
            .is_empty()
    );
    assert!(assignment_names(&g, "fresh.jpg", "album").await?.is_empty());
    Ok(())
}
