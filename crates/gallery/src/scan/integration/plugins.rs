use super::*;

#[sqlx::test]
async fn lua_tags_media_in_multiple_namespaces_and_preserves_owned_links(db: PgPool) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    install_tag_script(
        &mut g,
        r#"
return {
    api_version = 1,
    tags_for_media = function(media)
        assert(os == nil and io == nil and package == nil and loadfile == nil)
        if media.kind == "video" then
            return {"format::Video", "Travel"}
        end
        if media.path == "Ada/Trip/" .. media.name then
            return {"person::Sam", "theme::Blue", "Theme::blue", "person::Ada"}
        end
        return {}
    end
}
"#,
    )?;
    g.first_scan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    let tags = g.get("/api/options?q=theme%3A%3Ablue").await?;
    let tags = tags["tags"].as_array().expect("tags");
    assert_eq!(tags.len(), 1);
    let blue = tags[0]["id"].as_i64().expect("tag ID");
    let asset = g.id("2.jpg").await?;
    let second = g.id("10.jpg").await?;
    let video = g.id("clip.mp4").await?;
    let tags = g.get("/api/options?q=Travel").await?;
    let travel = tags["tags"][0]["id"].as_i64().expect("general tag ID");
    assert_eq!(
        g.get(&format!("/api/media?tags={travel}")).await?["items"][0]["id"],
        video
    );
    let sam = catalog::create_person(&g.state, "Sam").await?.id;
    let page = g
        .get(&format!("/api/media?person={sam}&tags={blue}"))
        .await?;
    assert_eq!(page["items"].as_array().expect("items").len(), 2);

    let response = g
        .post(
            &format!("/api/asset/{asset}/label"),
            json!({"tag_id":blue,"remove":true}),
        )
        .await?;
    assert_eq!(response.status(), 200);
    assert_eq!(
        g.post(
            &format!("/api/asset/{asset}/label"),
            json!({"tag":"album::Party"})
        )
        .await?
        .status(),
        200
    );
    assert_eq!(
        catalog::bulk_label(&g.state, &[video], vec![travel], None, false).await?,
        1
    );
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    let page = g.get(&format!("/api/media?tags={blue}")).await?;
    assert_eq!(page["items"].as_array().expect("items").len(), 1);
    assert_eq!(page["items"][0]["id"], second);
    let labels = g.get(&format!("/api/asset/{asset}/label")).await?;
    assert!(
        labels["tags"]
            .as_array()
            .expect("tags")
            .iter()
            .any(|tag| tag["name"] == "Party")
    );
    assert_eq!(
        g.get(&format!("/api/media?tags={travel}")).await?["items"][0]["id"],
        video
    );
    let labels = g.get(&format!("/api/asset/{second}/label")).await?;
    let people: Vec<_> = labels["people"]
        .as_array()
        .expect("people")
        .iter()
        .map(|person| person["name"].as_str().expect("person name"))
        .collect();
    assert!(people.contains(&"Ada"), "{people:?}");
    assert!(people.contains(&"Sam"), "{people:?}");
    assert!(labels["inferred_person"].is_null());
    assert_eq!(
        g.get(&format!("/api/media?album={}", g.album().await?))
            .await?["items"]
            .as_array()
            .expect("album")
            .len(),
        2
    );
    Ok(())
}

#[sqlx::test]
async fn lua_imports_empty_results_with_fallback_and_only_evaluates_new_paths(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let video = g.id("clip.mp4").await?;
    let manual = catalog::create_tag(&g.state, "theme", "Manual").await?.id;
    assert_eq!(
        g.post(
            &format!("/api/asset/{video}/label"),
            json!({"tag_id":manual})
        )
        .await?
        .status(),
        200
    );
    let source = g.state.settings.source.clone();
    fs::create_dir_all(source.join("New/Album"))?;
    fs::write(source.join("New/Album/01.jpg"), b"new photo")?;
    fs::write(source.join("Ada/Trip/first.jpg"), b"first photo")?;
    fs::write(source.join("Ada/Trip/second.jpg"), b"second photo")?;

    for (script, file, tag) in [
        ("first.lua", "first.jpg", "rank::First"),
        ("second.lua", "second.jpg", "rank::Second"),
    ] {
        fs::write(
            g.root.join(script),
            format!(
                "return {{api_version=1,tags_for_media=function(media) if media.name == '{file}' then return {{'{tag}'}} end return {{}} end}}"
            ),
        )?;
    }
    install_plugin_config(&mut g, &["first.lua", "second.lua"])?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");

    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM media")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(count, 7);
    assert_eq!(g.id("clip.mp4").await?, video);
    assert_eq!(
        g.get(&format!("/api/media?tags={manual}")).await?["items"][0]["id"],
        video
    );
    let empty = g.id("01.jpg").await?;
    let labels = g.get(&format!("/api/asset/{empty}/label")).await?;
    assert_eq!(labels["inferred_person"]["name"], "New");
    assert!(
        labels["tags"]
            .as_array()
            .expect("tags")
            .iter()
            .any(|tag| tag["namespace"] == "album" && tag["name"] == "Album")
    );
    assert!(
        !labels["tags"]
            .as_array()
            .expect("tags")
            .iter()
            .any(|tag| tag["name"] == "First" || tag["name"] == "Second")
    );

    fs::write(
        g.root.join("first.lua"),
        "return {api_version=1,tags_for_media=function() return {'rank::Accepted'} end}",
    )?;
    fs::write(
        g.root.join("second.lua"),
        "return {api_version=1,tags_for_media=function() return {} end}",
    )?;
    fs::write(source.join("Ada/Trip/third.jpg"), b"third photo")?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    let accepted = g.get("/api/options?q=rank%3A%3AAccepted").await?["tags"][0]["id"]
        .as_i64()
        .expect("tag ID");
    let accepted_media = g.get(&format!("/api/media?tags={accepted}")).await?;
    assert_eq!(accepted_media["items"].as_array().expect("items").len(), 1);
    assert_eq!(accepted_media["items"][0]["name"], "third.jpg");
    for (tag, file) in [("First", "first.jpg"), ("Second", "second.jpg")] {
        let id = g.get(&format!("/api/options?q=rank%3A%3A{tag}")).await?["tags"][0]["id"]
            .as_i64()
            .expect("tag ID");
        assert_eq!(
            g.get(&format!("/api/media?tags={id}")).await?["items"][0]["name"],
            file
        );
    }
    let empty_labels = g.get(&format!("/api/asset/{empty}/label")).await?;
    assert!(
        !empty_labels["tags"]
            .as_array()
            .expect("tags")
            .iter()
            .any(|tag| tag["name"] == "Accepted")
    );
    Ok(())
}

#[sqlx::test]
async fn lua_script_path_and_source_size_are_checked(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .tag_script = Some("tags.lua".into());
    g.rescan().await?;
    assert!(
        g.get("/api/status").await?["error"]
            .as_str()
            .is_some_and(|error| error.contains("absolute path"))
    );
    install_tag_script(&mut g, &" ".repeat(256 * 1024 + 1))?;
    g.rescan().await?;
    assert!(
        g.get("/api/status").await?["error"]
            .as_str()
            .is_some_and(|error| error.contains("256 KiB"))
    );
    Ok(())
}

#[sqlx::test]
async fn lua_reads_sidecars_and_inspects_the_library(db: PgPool) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    let album = g.state.settings.source.join("Ada/Trip");
    fs::write(album.join("2.jpg.labels"), b"SKIPtravel")?;
    install_tag_script(
        &mut g,
        r#"
local root = assert(gallery.fs.stat("."))
assert(root.kind == "directory" and root.size == nil)
return {
    api_version = 1,
    tags_for_media = function(media)
        local sidecar = media.path .. ".labels"
        local metadata, err = gallery.fs.stat(sidecar)
        if metadata == nil then
            assert(err == "not_found")
            local data, read_error = gallery.fs.read(sidecar)
            assert(data == nil and read_error == "not_found")
            return {}
        end
        assert(metadata.kind == "file" and metadata.size == 10)
        local entries = assert(gallery.fs.list("Ada/Trip"))
        assert(#entries == 3 and entries[1] == "10.jpg" and entries[3] == "2.jpg.labels")
        assert(gallery.fs.read(sidecar) == "SKIPtravel")
        return {"sidecar::" .. assert(gallery.fs.read(sidecar, 6, 4))}
    end,
}
"#,
    )?;
    g.first_scan().await?;
    let scan = g.get("/api/status").await?;
    assert_eq!(scan["state"], "done", "{scan}");
    let options = g.get("/api/options?q=sidecar%3A%3Atravel").await?;
    let id = options["tags"][0]["id"].as_i64().expect("sidecar tag");
    let page = g.get(&format!("/api/media?tags={id}")).await?;
    assert_eq!(page["items"].as_array().expect("items").len(), 1);
    assert_eq!(page["items"][0]["name"], "2.jpg");
    Ok(())
}

#[cfg(unix)]
#[sqlx::test]
async fn lua_filesystem_rejects_escape_paths_and_limits_io(db: PgPool) -> Result<()> {
    use std::os::unix::ffi::OsStringExt as _;

    let mut g = Gallery::new(db).await?;
    fs::write(g.root.join("outside.txt"), "outside the media library")?;
    std::os::unix::fs::symlink(
        g.root.join("outside.txt"),
        g.state.settings.source.join("escape-file"),
    )?;
    std::os::unix::fs::symlink(&g.root, g.state.settings.source.join("escape-dir"))?;
    fs::write(g.state.settings.source.join("new.jpg"), b"new photo")?;
    let weird = g
        .state
        .settings
        .source
        .join("Ada/Trip")
        .join(std::ffi::OsString::from_vec(b"bad\xff.jpg".to_vec()));
    fs::write(weird, b"non UTF-8 name")?;
    let many = g.state.settings.source.join(".many");
    fs::create_dir(&many)?;
    for index in 0..1025 {
        fs::write(many.join(format!("{index:04}.txt")), b"")?;
    }
    for (operation, message) in [
        (r#"gallery.fs.read("../outside.txt")"#, "relative"),
        (r#"gallery.fs.stat("/outside.txt")"#, "relative"),
        (r#"gallery.fs.read("escape-file")"#, "regular file"),
        (
            r#"gallery.fs.stat("escape-file")"#,
            "regular file or directory",
        ),
        (r#"gallery.fs.list("escape-dir")"#, "directory"),
        (r#"gallery.fs.stat("escape-dir/outside.txt")"#, "directory"),
        (r#"gallery.fs.read(".", 1)"#, "regular file"),
        (r#"gallery.fs.read("Ada/Trip/2.jpg", 1048577)"#, "1 MiB"),
        (
            r#"for i=1,33 do gallery.fs.stat(".") end"#,
            "filesystem call limit",
        ),
        (
            r#"gallery.fs.list(".many")"#,
            "listing limit of 1024 entries",
        ),
    ] {
        install_tag_script(
            &mut g,
            &format!(
                "return {{api_version=1,tags_for_media=function() {operation}; return {{}} end}}"
            ),
        )?;
        g.rescan().await?;
        let scan = g.get("/api/status").await?;
        assert_eq!(scan["state"], "failed", "{scan}");
        assert!(
            scan["error"]
                .as_str()
                .is_some_and(|error| error.contains(message)),
            "{scan}"
        );
    }
    install_tag_script(
        &mut g,
        r#"
return {api_version=1,tags_for_media=function(media)
    local entries = assert(gallery.fs.list("Ada/Trip"))
    assert(#entries == 2 and entries[1] == "10.jpg" and entries[2] == "2.jpg")
    if media.name == "new.jpg" then return {"unicode::Listed"} end
    return {}
end}
"#,
    )?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    assert_eq!(
        g.get("/api/options?q=unicode%3A%3AListed").await?["tags"][0]["name"],
        "Listed"
    );
    Ok(())
}

#[sqlx::test]
async fn lua_descriptions_are_seeded_and_manual_descriptions_take_precedence(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    install_tag_script(
        &mut g,
        "return {api_version=1,tags_for_media=function() return {{name='theme::Trip',description='  From Lua  '},{name='person::Ada',description='Person biography'}} end}",
    )?;
    g.first_scan().await?;
    let tags = g.get("/api/tags?q=theme%3A%3ATrip").await?;
    let tag = tags["items"][0]["id"].as_i64().expect("tag ID");
    let url = format!("/api/tags/{tag}");
    assert_eq!(tags["items"][0]["description"], "From Lua");
    assert_eq!(g.get(&url).await?["description"], "From Lua");
    let media_id = g.id("2.jpg").await?;
    let labels = g.get(&format!("/api/asset/{media_id}/label")).await?;
    let ada = labels["people"]
        .as_array()
        .expect("people")
        .iter()
        .find(|person| person["name"] == "Ada")
        .expect("plugin person");
    assert_eq!(ada["description"], "Person biography");

    assert_eq!(
        g.post(&url, json!({"description":"Manual"}))
            .await?
            .status(),
        200
    );
    install_tag_script(
        &mut g,
        "return {api_version=1,tags_for_media=function() return {{name='theme::Trip',description='Updated from Lua'}} end}",
    )?;
    fs::write(g.state.settings.source.join("new.jpg"), b"new photo")?;
    g.rescan().await?;
    assert_eq!(g.get(&url).await?["description"], "Manual");
    assert_eq!(
        decode(g.post(&url, json!({"description":""})).await?).await?["description"],
        "From Lua"
    );

    Ok(())
}

#[sqlx::test]
async fn lua_description_priority_is_deterministic_and_failed_scans_keep_the_previous_text(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    fs::write(
        g.root.join("first.lua"),
        "return {api_version=1,tags_for_media=function() return {{name='Featured',description='0 from first plugin'}} end}",
    )?;
    let last = g.root.join("last.lua");
    fs::write(
        &last,
        "return {api_version=1,tags_for_media=function(media) return {{name='Featured',description=media.name=='2.jpg' and 'Z from last plugin' or 'A from last plugin'}} end}",
    )?;
    install_plugin_config(&mut g, &["first.lua", "last.lua"])?;
    g.first_scan().await?;
    let options = g.get("/api/options?q=Featured").await?;
    assert_eq!(options["tags"][0]["description"], "A from last plugin");
    let tag = options["tags"][0]["id"].as_i64().expect("tag ID");

    fs::write(
        last,
        "return {api_version=1,tags_for_media=function(media) return {{name='Featured',description=media.name=='invalid.jpg' and string.rep('x', 4001) or 'Pending change'}} end}",
    )?;
    fs::write(g.state.settings.source.join("invalid.jpg"), b"new photo")?;
    g.rescan().await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "failed");
    assert!(
        status["error"]
            .as_str()
            .is_some_and(|error| error.contains("4,000 characters"))
    );
    assert_eq!(
        g.get(&format!("/api/tags/{tag}")).await?["description"],
        "A from last plugin"
    );
    let pending: i64 = sqlx::query_scalar("SELECT count(*) FROM scan_lua_descriptions")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(pending, 0);
    Ok(())
}

#[sqlx::test]
async fn lua_tie_break_keeps_higher_priority_then_smaller_text(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let path: String = sqlx::query_scalar("SELECT path FROM media WHERE name='2.jpg'")
        .fetch_one(&g.state.db)
        .await?;
    let scan: i64 = sqlx::query_scalar("INSERT INTO scans(state) VALUES('done') RETURNING id")
        .fetch_one(&g.state.db)
        .await?;
    let mut connection = g.state.db.acquire().await?;
    for (image, description, priority) in [("z.jpg", "z", 2), ("a.jpg", "a", 2), ("0.jpg", "0", 1)]
    {
        let tag = Tag {
            namespace: "topic".into(),
            name: "Tie Break".into(),
            key: "name:tie break".into(),
            image: Some(image.into()),
            description: Some(description.into()),
            plugin_priority: priority,
        };
        let file = FileEntry {
            path: path.clone(),
            name: "2.jpg".into(),
            kind: crate::media::MediaKind::Image,
            bytes: 10,
            modified: 0,
            lua_tags: Some(vec![tag]),
            has_plugin_person: false,
            has_plugin_album: false,
        };
        apply_lua_tags(&mut connection, scan, &[file]).await?;
    }

    let cover: (String, i32) = sqlx::query_as(
        "SELECT c.path,c.plugin_priority FROM scan_lua_covers c
         JOIN tags t ON t.id=c.tag_id
         WHERE c.scan_id=$1 AND t.namespace='topic' AND t.name='Tie Break'",
    )
    .bind(scan)
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(cover, ("a.jpg".into(), 2));
    let description: (String, i32) = sqlx::query_as(
        "SELECT d.description,d.plugin_priority FROM scan_lua_descriptions d
         JOIN tags t ON t.id=d.tag_id
         WHERE d.scan_id=$1 AND t.namespace='topic' AND t.name='Tie Break'",
    )
    .bind(scan)
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(description, ("a".into(), 2));
    Ok(())
}

#[sqlx::test]
async fn lua_cover_uses_catalog_preview_and_keeps_manual_cover(db: PgPool) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    install_tag_script(
        &mut g,
        r#"
return {api_version=1,tags_for_media=function(media)
    if media.path:match("^Ada/Trip/") then
        return {{name="theme::Featured",image=media.path}}
    end
    return {}
end}
"#,
    )?;
    g.first_scan().await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "done", "{status}");
    let tag = g.get("/api/options?q=theme%3A%3AFeatured").await?["tags"][0]["id"]
        .as_i64()
        .expect("tag ID");
    let chosen = g.id("10.jpg").await?;
    assert_eq!(
        tag_media::automatic_cover(&g.state, tag).await?,
        Some((chosen, 1))
    );
    let cache = crate::media::preview_path(&g.state, chosen, 1, crate::media::Variant::Grid, "");
    fs::create_dir_all(cache.parent().expect("cache path"))?;
    fs::write(cache, b"catalog preview")?;
    let url = format!("/api/tags/{tag}/cover");
    let cover_request = || {
        Request::get(&url)
            .header("cookie", &g.cookie)
            .body(Body::empty())
    };
    let response = g.request(cover_request()?).await?;
    assert_eq!(response.status(), 200);
    assert_eq!(to_bytes(response.into_body(), 64).await?, "catalog preview");

    let manual = [255, 216, 255, 4, 255, 217];
    let response = g
        .request(
            Request::post(&url)
                .header("cookie", &g.cookie)
                .header("x-gallery-request", "1")
                .body(Body::from(manual.to_vec()))?,
        )
        .await?;
    assert_eq!(response.status(), 200);
    g.rescan().await?;
    let response = g.request(cover_request()?).await?;
    assert_eq!(to_bytes(response.into_body(), 64).await?.as_ref(), manual);
    assert_eq!(
        g.post(&format!("{url}/reset"), json!({})).await?.status(),
        200
    );
    let response = g.request(cover_request()?).await?;
    assert_eq!(to_bytes(response.into_body(), 64).await?, "catalog preview");
    Ok(())
}

#[sqlx::test]
async fn lua_cover_accepts_an_unindexed_jpeg_and_keeps_previous_cover_on_failure(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    let image = [255, 216, 255, 1, 255, 217];
    fs::write(g.state.settings.source.join(".cover.jpg"), image)?;
    install_tag_script(
        &mut g,
        "return {api_version=1,tags_for_media=function() return {{name='Featured',image='.cover.jpg'}} end}",
    )?;
    g.first_scan().await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "done", "{status}");
    let tag = g.get("/api/options?q=Featured").await?["tags"][0]["id"]
        .as_i64()
        .expect("tag ID");
    let cover = tag_media::stored_cover(&g.state, tag)
        .await?
        .expect("Lua JPEG");
    assert_eq!(cover.image.as_deref(), Some(image.as_slice()));

    fs::write(g.state.settings.source.join(".cover.jpg"), b"broken JPEG")?;
    fs::remove_file(g.state.settings.source.join("Ada/clip.mp4"))?;
    fs::write(g.state.settings.source.join("new.jpg"), b"new photo")?;
    install_tag_script(
        &mut g,
        "return {api_version=1,tags_for_media=function() return {{name='New Cover',image='.cover.jpg'}} end}",
    )?;
    g.rescan().await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "failed", "{status}");
    assert!(
        status["error"]
            .as_str()
            .is_some_and(|error| error.contains("JPEG up to 1 MiB")),
        "{status}"
    );
    let cover = tag_media::stored_cover(&g.state, tag)
        .await?
        .expect("previous Lua JPEG");
    assert_eq!(cover.image.as_deref(), Some(image.as_slice()));
    assert_eq!(
        g.get("/api/media?kind=video").await?["items"][0]["name"],
        "clip.mp4"
    );
    let pending: i64 = sqlx::query_scalar("SELECT count(*) FROM scan_lua_covers")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(pending, 0);
    Ok(())
}
