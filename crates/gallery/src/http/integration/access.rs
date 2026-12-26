use super::*;

#[sqlx::test]
async fn catalog_timings_are_returned_only_for_authenticated_list_requests(
    db: PgPool,
) -> Result<()> {
    let g = Gallery::new(db).await?;
    for path in [
        "/api/albums",
        "/api/tags?scope=person",
        "/api/sites",
        "/api/media",
    ] {
        let response = g
            .request(
                Request::get(path)
                    .header("cookie", &g.cookie)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), 200);
        let timings = response.headers()["server-timing"].to_str()?;
        for key in ["server;dur=", "pool;dur=", "db;dur="] {
            assert!(timings.contains(key), "{path}: {timings}");
        }
    }
    let response = g
        .request(Request::get("/api/albums").body(Body::empty())?)
        .await?;
    assert_eq!(response.status(), 401);
    assert!(!response.headers().contains_key("server-timing"));
    Ok(())
}

#[sqlx::test]
async fn health_reports_database_availability_without_a_session(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let health = || Request::get("/health").body(Body::empty());
    assert_eq!(g.request(health()?).await?.status(), 204);
    g.state.db.close().await;
    assert_eq!(g.request(health()?).await?.status(), 503);
    Ok(())
}

#[sqlx::test]
async fn logout_revokes_existing_cookie(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    assert_eq!(g.get("/api/session").await?["authenticated"], true);
    assert!(
        g.post("/api/logout", json!({}))
            .await?
            .status()
            .is_success()
    );
    let response = g
        .request(
            Request::get("/api/media")
                .header("cookie", &g.cookie)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), 401);
    Ok(())
}

#[sqlx::test]
async fn writes_require_gallery_header_even_with_cookie(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let before: i64 = sqlx::query_scalar("SELECT count(*) FROM scans")
        .fetch_one(&g.state.db)
        .await?;
    let response = g
        .request(
            Request::post("/api/scan")
                .header("cookie", &g.cookie)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), 403);
    assert_eq!(decode(response).await?["code"], "forbidden_request");
    let after: i64 = sqlx::query_scalar("SELECT count(*) FROM scans")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(after, before);
    Ok(())
}

#[sqlx::test]
async fn unauthenticated_original_is_private(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let response = g
        .request(
            Request::get(format!("/api/original/{}", g.id("clip.mp4").await?))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), 401);
    assert_eq!(response.headers()["cache-control"], "private, no-store");
    Ok(())
}

#[sqlx::test]
async fn setup_rejects_an_unavailable_source(db: PgPool) -> Result<()> {
    let g = Gallery::unconfigured(db).await?;
    fs::rename(&g.state.settings.source, g.root.join("offline"))?;
    let response = g.post("/api/setup", json!({})).await?;
    assert_eq!(response.status(), 409);
    assert_eq!(decode(response).await?["code"], "setup_source_unavailable");
    assert_eq!(g.get("/api/status").await?["setup_complete"], false);
    assert_eq!(g.get("/api/status").await?["state"], "idle");
    Ok(())
}

#[sqlx::test]
async fn passwordless_mode_allows_direct_access_and_keeps_write_header_check(
    db: PgPool,
) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .password = None;
    let session = g
        .request(Request::get("/api/session").body(Body::empty())?)
        .await?;
    assert_eq!(session.status(), 200);
    assert_eq!(
        decode(session).await?,
        json!({"authenticated":true,"auth_required":false})
    );
    let refused = g
        .request(Request::post("/api/setup").body(Body::empty())?)
        .await?;
    assert_eq!(refused.status(), 403);
    g.cookie.clear();
    assert_eq!(g.post("/api/setup", json!({})).await?.status(), 200);
    tick(&g.state).await?;
    assert!(
        g.get("/api/media").await?["items"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
    );
    for (path, body) in [
        ("/api/login", json!({"password":""})),
        ("/api/logout", json!({})),
    ] {
        let response = g.post(path, body).await?;
        assert_eq!(response.status(), 200);
        assert!(response.headers().get("set-cookie").is_none());
        assert_eq!(decode(response).await?["auth_required"], false);
    }
    Ok(())
}

#[sqlx::test]
async fn one_character_admin_password_still_requires_login(db: PgPool) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    let random = uuid::Uuid::new_v4().simple().to_string();
    let password = &random[..1];
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .password = Some(auth::hash_password(password)?);
    g.cookie.clear();
    let denied = g
        .request(Request::get("/api/session").body(Body::empty())?)
        .await?;
    assert_eq!(denied.status(), 401);
    assert_eq!(
        g.post("/api/login", json!({"password":"wrong"}))
            .await?
            .status(),
        401
    );
    let response = g.post("/api/login", json!({"password":password})).await?;
    assert_eq!(response.status(), 200);
    assert!(response.headers().get("set-cookie").is_some());
    assert_eq!(decode(response).await?["auth_required"], true);
    Ok(())
}

#[sqlx::test]
async fn failed_logins_are_limited_per_client(db: PgPool) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    let password = uuid::Uuid::new_v4().to_string();
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .password = Some(auth::hash_password(&password)?);
    g.cookie.clear();
    let blocked: IpAddr = "192.0.2.1".parse()?;
    for _ in 0..5 {
        let response = g
            .post_from(blocked, "/api/login", json!({"password":"wrong"}))
            .await?;
        assert_eq!(response.status(), 401);
    }
    let limited = g
        .post_from(blocked, "/api/login", json!({"password":password}))
        .await?;
    assert_eq!(limited.status(), 429);
    assert!(limited.headers().get("retry-after").is_some());
    assert_eq!(decode(limited).await?["code"], "too_many_attempts");
    let other: IpAddr = "192.0.2.2".parse()?;
    let allowed = g
        .post_from(other, "/api/login", json!({"password":password}))
        .await?;
    assert_eq!(allowed.status(), 200);
    assert!(allowed.headers().get("set-cookie").is_some());
    Ok(())
}

#[sqlx::test]
async fn responses_include_security_headers(db: PgPool) -> Result<()> {
    let mut g = Gallery::unconfigured(db).await?;
    let response = g
        .request(Request::get("/health").body(Body::empty())?)
        .await?;
    assert_eq!(response.status(), 204);
    let headers = response.headers();
    let csp = headers["content-security-policy"].to_str()?;
    assert!(csp.contains("default-src 'self'"));
    assert!(csp.contains("script-src 'self'"));
    assert!(csp.contains("frame-ancestors 'none'"));
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(headers["x-frame-options"], "DENY");
    assert_eq!(headers["referrer-policy"], "no-referrer");
    assert!(headers.contains_key("permissions-policy"));
    assert_eq!(headers["cross-origin-opener-policy"], "same-origin");
    assert_eq!(headers["cross-origin-resource-policy"], "same-origin");
    assert_eq!(headers["strict-transport-security"], "max-age=31536000");

    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .secure_cookie = false;
    let response = g
        .request(Request::get("/health").body(Body::empty())?)
        .await?;
    assert!(!response.headers().contains_key("strict-transport-security"));
    Ok(())
}

#[sqlx::test]
async fn rebuild_requires_completed_setup(db: PgPool) -> Result<()> {
    let g = Gallery::unconfigured(db).await?;
    let response = g
        .post(
            "/api/scan/rebuild",
            json!({"confirmed": true, "confirmation": "REBUILD"}),
        )
        .await?;
    assert_eq!(response.status(), 409);
    assert_eq!(decode(response).await?["code"], "setup_required");
    Ok(())
}

#[sqlx::test]
async fn health_times_out_when_database_pool_is_exhausted(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with((*g.state.db.connect_options()).clone())
        .await?;
    let holder = pool.acquire().await?;
    let state = crate::State {
        db: pool,
        settings: g.state.settings.clone(),
        mounts: Default::default(),
        login: Default::default(),
    };
    let response = super::super::router(state)
        .oneshot(Request::get("/health").body(Body::empty())?)
        .await?;
    assert_eq!(response.status(), 503);
    drop(holder);
    Ok(())
}
