use super::*;

#[sqlx::test]
async fn plugins_run_in_config_order_and_share_previous_tags(db: PgPool) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    fs::write(
        g.root.join("first.lua"),
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.name == "2.jpg" then return {"rank::First", "rank::first"} end
    if media.name == "50%_off.jpg" then
        return {{name="theme::Ordered",image="Ada/Trip/10.jpg"}}
    end
    return {"general::Fallback"}
end}
"#,
    )?;
    fs::write(
        g.root.join("second.lua"),
        r#"
return {api_version=1,tags_for_media=function(media)
    if #media.tags == 1 and media.tags[1]:lower() == "rank::first" then
        return {{name="theme::Ordered",image=media.path}, "rank::Second"}
    end
    return {"general::Fallback"}
end}
"#,
    )?;
    // The configuration takes precedence over the legacy single-script setting.
    install_tag_script(&mut g, "invalid legacy Lua")?;
    install_plugin_config(&mut g, &["first.lua", "second.lua"])?;
    g.first_scan().await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "done", "{status}");
    let tag = g.get("/api/options?q=theme%3A%3AOrdered").await?["tags"][0]["id"]
        .as_i64()
        .expect("tag ID");
    assert_eq!(
        tag_media::automatic_cover(&g.state, tag).await?,
        Some((g.id("2.jpg").await?, 1))
    );
    let second = g.get("/api/options?q=rank%3A%3ASecond").await?["tags"][0]["id"]
        .as_i64()
        .expect("tag ID");
    let page = g.get(&format!("/api/media?tags={second}")).await?;
    assert_eq!(page["items"][0]["name"], "2.jpg");

    install_plugin_config(&mut g, &["second.lua", "first.lua"])?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    assert_eq!(
        tag_media::automatic_cover(&g.state, tag).await?,
        Some((g.id("2.jpg").await?, 1))
    );
    assert_eq!(
        g.get(&format!("/api/media?tags={second}")).await?["items"][0]["name"],
        "2.jpg"
    );
    Ok(())
}

#[sqlx::test]
async fn empty_plugin_config_disables_legacy_script_and_invalid_configs_fail(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    install_tag_script(&mut g, "invalid legacy Lua")?;
    install_plugin_config(&mut g, &[])?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    let config = g.root.join("scan-plugins.json");
    for (json, error) in [
        ("[]".into(), "Invalid scan plugin configuration JSON"),
        (r#"{"plugins":[""]}"#.into(), "paths must not be empty"),
        (r#"{"plugins":["missing.lua"]}"#.into(), "missing.lua"),
        (
            serde_json::to_string(&json!({"plugins":vec!["same.lua";17]}))?,
            "at most 16",
        ),
        (" ".repeat(64 * 1024 + 1), "64 KiB"),
    ] {
        fs::write(&config, json)?;
        g.rescan().await?;
        let status = g.get("/api/status").await?;
        assert_eq!(status["state"], "failed", "{status}");
        assert!(
            status["error"]
                .as_str()
                .is_some_and(|message| message.contains(error)),
            "{status}"
        );
    }
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .scan_plugins_config = Some(g.root.join("missing-plugins.json"));
    g.rescan().await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "failed", "{status}");
    assert!(
        status["error"]
            .as_str()
            .is_some_and(|message| message.contains("Could not open scan plugin configuration")),
        "{status}"
    );
    Ok(())
}

#[sqlx::test]
async fn changed_plugin_order_aborts_resuming_scan_before_reconciliation(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    fs::write(
        g.root.join("one.lua"),
        "return {api_version=1,tags_for_media=function() return {} end}",
    )?;
    fs::write(
        g.root.join("two.lua"),
        "return {api_version=1,tags_for_media=function() return {'Second'} end}",
    )?;
    install_plugin_config(&mut g, &["one.lua", "two.lua"])?;
    let revision = super::super::TagScripts::load(
        g.state.settings.scan_plugins_config.as_deref(),
        None,
        &g.state.settings.source,
    )
    .await?
    .revision;
    let id = queue(&g.state.db).await?;
    sqlx::query(
        "UPDATE scans SET state='running', lua_revision=$2, source_mounts=(SELECT mounts FROM gallery_setup) WHERE id=$1",
    )
        .bind(id)
        .bind(revision)
        .execute(&g.state.db)
        .await?;
    install_plugin_config(&mut g, &["two.lua", "one.lua"])?;
    fs::remove_file(g.state.settings.source.join("Ada/clip.mp4"))?;
    tick(&g.state).await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "failed");
    assert!(
        status["error"]
            .as_str()
            .is_some_and(|message| message.contains("plugins changed")),
        "{status}"
    );
    assert_eq!(
        g.get("/api/media?kind=video").await?["items"][0]["name"],
        "clip.mp4"
    );
    Ok(())
}
