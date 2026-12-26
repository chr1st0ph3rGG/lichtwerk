use super::*;

#[sqlx::test]
async fn manual_rebuild_requires_confirmation_and_replaces_the_catalog(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let old_id = g.id("2.jpg").await?;
    let old_album = g.album().await?;
    let tag = catalog::create_tag(&g.state, "", "Manual").await?.id;
    catalog::bulk_label(&g.state, &[old_id], vec![tag], None, false).await?;
    let source = g.state.settings.source.join("Ada/Trip/2.jpg");
    let original = fs::read(&source)?;
    let endpoint = "/api/scan/rebuild";
    let confirm = json!({"confirmed":true,"confirmation":"REBUILD"});
    for body in [
        json!({"confirmed":false,"confirmation":"REBUILD"}),
        json!({"confirmed":true,"confirmation":"rebuild"}),
    ] {
        assert_eq!(g.post(endpoint, body).await?.status(), 400);
    }
    assert_eq!(g.get("/api/status").await?["state"], "done");
    queue(&g.state.db).await?;
    assert_eq!(g.post(endpoint, confirm.clone()).await?.status(), 409);
    tick(&g.state).await?;
    assert_eq!(g.id("2.jpg").await?, old_id);

    install_tag_script(
        &mut g,
        "return {api_version=1,tags_for_media=function() return {'topic::Fresh import'} end}",
    )?;
    assert_eq!(g.post(endpoint, confirm.clone()).await?.status(), 200);
    assert_eq!(g.post(endpoint, confirm).await?.status(), 409);
    assert_eq!(g.get("/api/status").await?["rebuild"], true);
    assert_eq!(g.id("2.jpg").await?, old_id);
    tick(&g.state).await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "done", "{status}");
    assert_eq!(status["rebuild"], true);
    assert_ne!(g.id("2.jpg").await?, old_id);
    assert_ne!(g.album().await?, old_album);
    assert_eq!(g.get("/api/options?q=Manual").await?["tags"], json!([]));
    assert_eq!(
        g.get("/api/options?q=Fresh%20import").await?["tags"][0]["name"],
        "Fresh import"
    );
    assert_eq!(fs::read(source)?, original);
    assert_eq!(status["setup_complete"], true);
    Ok(())
}

#[sqlx::test]
async fn rebuild_restores_catalog_views_and_foreign_keys(db: PgPool) -> Result<()> {
    let g = Gallery::unconfigured(db).await?;
    fs::write(g.state.settings.source.join("plain.jpg"), b"plain")?;
    g.first_scan().await?;
    let request = json!({"confirmed":true,"confirmation":"REBUILD"});
    assert_eq!(g.post("/api/scan/rebuild", request).await?.status(), 200);
    tick(&g.state).await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");

    let media = g.id("plain.jpg").await?;
    let album = catalog::create_tag(&g.state, "album", "Rebuilt album")
        .await?
        .id;
    let site = catalog::create_tag(&g.state, "site", "Rebuilt site")
        .await?
        .id;
    let response = g
        .post(
            "/api/media/labels",
            json!({"media_ids":[media],"tag_ids":[site]}),
        )
        .await?;
    let status = response.status();
    let body = decode(response).await?;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        g.post(&format!("/api/album/{album}/label"), json!({"tag_id":site}))
            .await?
            .status(),
        200
    );
    let media_views: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM media_tag_assignments
         WHERE tag_id=$1 AND tag_namespace='site' AND media_id=$2",
    )
    .bind(site)
    .bind(media)
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(media_views, 1);
    let album_views: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM tag_assignments WHERE tag_id=$1 AND owner_tag_id=$2",
    )
    .bind(site)
    .bind(album)
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(album_views, 1);

    // The rebuilt tables keep their foreign keys: invalid assignments fail.
    let result = sqlx::query(
        "INSERT INTO media_tags(media_id,tag_id,tag_namespace) VALUES($1,2147483647,'topic')",
    )
    .bind(media)
    .execute(&g.state.db)
    .await;
    assert!(
        matches!(result, Err(sqlx::Error::Database(ref error)) if error.is_foreign_key_violation()),
        "{result:?}"
    );
    let result = sqlx::query("UPDATE media SET site_id=2147483647 WHERE id=$1")
        .bind(media)
        .execute(&g.state.db)
        .await;
    assert!(
        matches!(result, Err(sqlx::Error::Database(ref error)) if error.is_foreign_key_violation()),
        "{result:?}"
    );
    Ok(())
}

#[sqlx::test]
async fn failed_rebuild_preserves_the_previous_catalog(db: PgPool) -> Result<()> {
    let mut g = Gallery::new(db).await?;
    let id = g.id("2.jpg").await?;
    let tag = catalog::create_tag(&g.state, "", "Manual").await?.id;
    catalog::bulk_label(&g.state, &[id], vec![tag], None, false).await?;
    install_tag_script(
        &mut g,
        "return {api_version=1,tags_for_media=function(media) if media.name == '50%_off.jpg' then error('rebuild failure') end return {'topic::Fresh import'} end}",
    )?;
    let request = json!({"confirmed":true,"confirmation":"REBUILD"});
    assert_eq!(g.post("/api/scan/rebuild", request).await?.status(), 200);
    tick(&g.state).await?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "failed", "{status}");
    assert!(
        status["error"]
            .as_str()
            .is_some_and(|error| error.contains("rebuild failure"))
    );
    assert_eq!(g.id("2.jpg").await?, id);
    assert_eq!(
        g.get(&format!("/api/media?tags={tag}")).await?["items"][0]["id"],
        id
    );
    assert_eq!(
        g.get("/api/options?q=Fresh%20import").await?["tags"],
        json!([])
    );
    let schemas: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_namespace WHERE nspname ~ '^rebuild_catalog_(old_)?[0-9]+$'",
    )
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(schemas, 0);
    Ok(())
}

#[sqlx::test]
async fn rebuild_does_not_block_preview_requests(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let old_id = g.id("2.jpg").await?;
    for album in 0..300 {
        let directory = g
            .state
            .settings
            .source
            .join("Bulk")
            .join(format!("Album{album:03}"));
        fs::create_dir_all(&directory)?;
        fs::write(directory.join("01.jpg"), b"0123456789")?;
    }
    let queued = super::super::queue_rebuild(&g.state.db)
        .await?
        .expect("queued rebuild");
    let state = g.state.clone();
    let scan = tokio::spawn(async move { tick(&state).await });
    loop {
        let status: String = sqlx::query_scalar("SELECT state FROM scans WHERE id=$1")
            .bind(queued)
            .fetch_one(&g.state.db)
            .await?;
        if status == "running" {
            break;
        }
        assert!(!scan.is_finished(), "rebuild finished before it started");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        !scan.is_finished(),
        "rebuild fixture finished before the preview request"
    );
    let request = Request::get(format!("/api/preview/{old_id}/1/grid"))
        .header("cookie", &g.cookie)
        .body(Body::empty())?;
    let response = tokio::time::timeout(Duration::from_secs(2), g.request(request))
        .await
        .expect("preview request blocked by the rebuild")?;
    assert_eq!(response.status(), 202);
    scan.await.expect("rebuild task")?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    assert!(g.id("2.jpg").await? > old_id);
    let schemas: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_namespace WHERE nspname ~ '^rebuild_catalog_(old_)?[0-9]+$'",
    )
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(schemas, 0);
    Ok(())
}

#[cfg(unix)]
#[sqlx::test]
async fn rebuild_rolls_back_if_it_cannot_read_the_entire_source(db: PgPool) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let g = Gallery::new(db).await?;
    let id = g.id("2.jpg").await?;
    let directory = g.state.settings.source.join("Ada/Trip");
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o000))?;
    let result = async {
        let payload = json!({"confirmed":true,"confirmation":"REBUILD"});
        assert_eq!(g.post("/api/scan/rebuild", payload).await?.status(), 200);
        tick(&g.state).await
    }
    .await;
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o755))?;
    result?;
    let status = g.get("/api/status").await?;
    assert_eq!(status["state"], "failed", "{status}");
    assert!(
        status["error"]
            .as_str()
            .is_some_and(|error| error.contains("Ada/Trip"))
    );
    assert_eq!(g.id("2.jpg").await?, id);
    Ok(())
}

async fn schema_has_relation(
    connection: &mut sqlx::PgConnection,
    schema: &str,
    name: &str,
) -> sqlx::Result<bool> {
    let oid: Option<i64> = sqlx::query_scalar(
        "SELECT c.oid::bigint FROM pg_class c
         JOIN pg_namespace n ON n.oid=c.relnamespace
         WHERE n.nspname=$1 AND c.relname=$2",
    )
    .bind(schema)
    .bind(name)
    .fetch_optional(connection)
    .await?;
    Ok(oid.is_some())
}

#[sqlx::test]
async fn prepare_rebuild_reuses_an_existing_staging_schema(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let mut connection = g.state.db.acquire().await?;
    let scan = 424_242i64;
    let schema = format!("rebuild_catalog_{scan}");
    sqlx::query(&format!("CREATE SCHEMA {schema}"))
        .execute(&mut *connection)
        .await?;
    sqlx::query(&format!("CREATE TABLE {schema}.sentinel (id int)"))
        .execute(&mut *connection)
        .await?;
    assert_eq!(prepare_rebuild(&mut connection, scan).await?, schema);
    assert!(schema_has_relation(&mut connection, &schema, "sentinel").await?);
    assert!(!schema_has_relation(&mut connection, &schema, "media").await?);
    let search_path: String = sqlx::query_scalar("SHOW search_path")
        .fetch_one(&mut *connection)
        .await?;
    assert!(search_path.contains(&schema), "{search_path}");
    sqlx::query("SET search_path TO public")
        .execute(&mut *connection)
        .await?;
    sqlx::query(&format!("DROP SCHEMA {schema} CASCADE"))
        .execute(&mut *connection)
        .await?;
    Ok(())
}
