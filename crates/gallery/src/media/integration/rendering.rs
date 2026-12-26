use super::*;

#[sqlx::test]
async fn rebuild_retires_old_preview_files_for_the_worker(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let id = g.id("2.jpg").await?;
    let old = preview_path(&g.state, id, 1, Variant::Grid, "1.webp");
    write_cached_file(&old)?;
    record_cache(&g, id, Variant::Grid, "1.webp").await?;
    crate::scan::queue_rebuild(&g.state.db)
        .await?
        .expect("queued rebuild");
    crate::scan::tick(&g.state).await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    let new = preview_path(&g.state, g.id("2.jpg").await?, 1, Variant::Grid, "1.webp");
    assert_ne!(new, old);
    write_cached_file(&new)?;
    remove_retired_previews(&g.state).await?;
    assert!(!old.exists());
    assert!(new.exists());
    let pending: i64 = sqlx::query_scalar("SELECT count(*) FROM retired_previews")
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(pending, 0);
    Ok(())
}

#[sqlx::test]
async fn worker_renders_both_image_sizes(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    generate_photo(&g).await?;
    let id = g.id("2.jpg").await?;
    for (variant, width) in [(Variant::Grid, "480"), (Variant::Large, "1600")] {
        preview(&g.state, id, 1, variant).await?;
        assert!(next(&g.state).await?);
        let path = published(&g, id, variant, Format::Webp).await?;
        let actual = run_tool(
            Command::new("ffprobe")
                .args([
                    "-v",
                    "error",
                    "-show_entries",
                    "stream=width",
                    "-of",
                    "csv=p=0",
                ])
                .arg(path),
        )
        .await?;
        assert_eq!(std::str::from_utf8(&actual)?.trim(), width);
    }
    assert!(!next(&g.state).await?);
    Ok(())
}

#[sqlx::test]
async fn encoding_changes_replace_saved_thumbnails_and_regenerate_large_previews_on_demand(
    db: PgPool,
) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    generate_photo(&g).await?;
    let id = g.id("2.jpg").await?;
    let settings = "/api/preview-settings";
    let initial = g.get(settings).await?;
    assert_eq!(initial["grid"], json!({"format": "webp", "quality": 85}));
    assert_eq!(initial["large"], json!({"format": "webp", "quality": 92}));
    assert_eq!(initial["persistent_bytes"], 0);

    let old = preview_path(&g.state, id, 1, Variant::Grid, "");
    write_cached_file(&old)?;
    record_cache(&g, id, Variant::Grid, "").await?;
    let path = format!("/api/preview/{id}/1/grid");
    let request = |url: &str, etag: Option<axum::http::HeaderValue>| {
        let mut request = axum::http::Request::get(url).header("cookie", &g.cookie);
        if let Some(etag) = etag {
            request = request.header("if-none-match", etag);
        }
        request.body(axum::body::Body::empty())
    };
    assert_eq!(
        g.request(request(&path, None)?).await?.headers()["content-type"],
        "image/jpeg"
    );

    preview(&g.state, id, 1, Variant::Large).await?;
    // The raster request above raised its priority. Render through both jobs.
    assert!(next(&g.state).await?);
    assert!(next(&g.state).await?);
    let old_grid = published(&g, id, Variant::Grid, Format::Webp).await?;
    let old_large = published(&g, id, Variant::Large, Format::Webp).await?;
    let old_etag = g.request(request(&path, None)?).await?.headers()["etag"].clone();
    assert_eq!(
        g.request(request(&path, Some(old_etag.clone()))?)
            .await?
            .status(),
        304
    );

    assert_eq!(
        g.post(
            settings,
            json!({
                "grid": {"format": "avif", "quality": 0},
                "large": {"format": "jpeg", "quality": 88},
            })
        )
        .await?
        .status(),
        400
    );
    let options = json!({
        "grid": {"format": "jpeg", "quality": 85},
        "large": {"format": "avif", "quality": 75},
    });
    assert_eq!(g.post(settings, options.clone()).await?.status(), 200);
    let fallback = g.request(request(&path, Some(old_etag.clone()))?).await?;
    assert_eq!(fallback.status(), 200);
    assert_eq!(fallback.headers()["content-type"], "image/webp");
    assert_eq!(fallback.headers()["cache-control"], "private, no-store");
    assert!(old_grid.exists());
    assert!(next(&g.state).await?);
    let new_grid = published(&g, id, Variant::Grid, Format::Jpeg).await?;
    let response = g.request(request(&path, Some(old_etag))?).await?;
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "image/jpeg");
    assert!(!next(&g.state).await?);

    let large = format!("/api/preview/{id}/1/large");
    assert_eq!(g.request(request(&large, None)?).await?.status(), 202);
    assert!(next(&g.state).await?);
    let new_large = published(&g, id, Variant::Large, Format::Avif).await?;
    assert_eq!(
        g.request(request(&large, None)?).await?.headers()["content-type"],
        "image/avif"
    );
    assert_eq!(
        g.get(settings).await?["persistent_bytes"],
        fs::metadata(&new_grid)?.len()
    );
    assert_eq!(g.post(settings, options).await?.status(), 200);
    assert!(!next(&g.state).await?);
    remove_retired_previews(&g.state).await?;
    assert!(!old.exists() && !old_grid.exists() && !old_large.exists());
    assert!(new_grid.exists() && new_large.exists());
    Ok(())
}

#[sqlx::test]
async fn environment_overrides_lock_preview_options_and_win_over_saves(db: PgPool) -> Result<()> {
    let mut g = gallery_with_empty_queue(db).await?;
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .preview_overrides = profiles::EnvOverrides {
        grid: profiles::FieldOverrides {
            format: Some(Format::Jpeg),
            quality: Some(72),
        },
        large: profiles::FieldOverrides {
            format: None,
            quality: Some(65),
        },
    };
    profiles::apply_env(&g.state).await?;
    let initial = g.get("/api/preview-settings").await?;
    assert_eq!(initial["grid"], json!({"format": "jpeg", "quality": 72}));
    assert_eq!(initial["large"], json!({"format": "webp", "quality": 65}));
    assert_eq!(
        initial["defaults"],
        json!({
            "grid": {"format": "webp", "quality": 85},
            "large": {"format": "webp", "quality": 92},
        })
    );
    assert_eq!(
        initial["overrides"],
        json!({
            "grid": {"format": true, "quality": true},
            "large": {"format": false, "quality": true},
        })
    );

    let response = g
        .post(
            "/api/preview-settings",
            json!({
                "grid": {"format": "avif", "quality": 90},
                "large": {"format": "avif", "quality": 75},
            }),
        )
        .await?;
    assert_eq!(response.status(), 200);
    let saved = decode(response).await?;
    assert_eq!(saved["grid"], json!({"format": "jpeg", "quality": 72}));
    assert_eq!(saved["large"], json!({"format": "avif", "quality": 65}));

    let response = g
        .post(
            "/api/preview-settings",
            json!({
                "grid": initial["defaults"]["grid"],
                "large": initial["defaults"]["large"],
            }),
        )
        .await?;
    assert_eq!(response.status(), 200);
    let reset = decode(response).await?;
    assert_eq!(reset["grid"], json!({"format": "jpeg", "quality": 72}));
    assert_eq!(reset["large"], json!({"format": "webp", "quality": 65}));
    Ok(())
}

#[sqlx::test]
async fn worker_extracts_video_poster_and_metadata(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    let mut settings = profiles::settings(&g.state).await?;
    settings.grid.format = Format::Avif;
    profiles::save(&g.state, &settings).await?;
    run_tool(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=128x96:rate=5",
                "-t",
                "1",
                "-c:v",
                "libx264",
                "-threads",
                "1",
                "-y",
            ])
            .arg(g.state.settings.source.join("Ada/clip.mp4")),
    )
    .await?;
    let id = g.id("clip.mp4").await?;
    preview(&g.state, id, 1, Variant::Grid).await?;
    assert!(next(&g.state).await?);
    published(&g, id, Variant::Grid, Format::Avif).await?;
    let metadata: Value = sqlx::query_scalar("SELECT video_metadata FROM media WHERE id=$1")
        .bind(id)
        .fetch_one(&g.state.db)
        .await?;
    assert_eq!(metadata["streams"][0]["codec_name"], "h264");
    assert_eq!(metadata["streams"][0]["width"], 128);
    assert_eq!(metadata["streams"][0]["height"], 96);
    Ok(())
}

#[sqlx::test]
async fn video_hover_previews_are_three_separate_frames(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    let input = g.state.settings.source.join("Ada/clip.mp4");
    run_tool(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=128x96:rate=5",
                "-t",
                "2",
                "-c:v",
                "libx264",
                "-threads",
                "1",
                "-y",
            ])
            .arg(input),
    )
    .await?;
    let id = g.id("clip.mp4").await?;
    let mut frames = Vec::new();
    for variant in [Variant::VideoStart, Variant::VideoMiddle, Variant::VideoEnd] {
        assert!(matches!(
            preview(&g.state, id, 1, variant).await?,
            Preview::Pending
        ));
        assert!(next(&g.state).await?);
        frames.push(fs::read(published(&g, id, variant, Format::Webp).await?)?);
    }
    assert_ne!(frames[0], frames[1]);
    assert_ne!(frames[1], frames[2]);
    assert_ne!(frames[0], frames[2]);
    Ok(())
}

#[sqlx::test]
async fn video_render_handles_jpeg_and_webp_profiles(db: PgPool) -> Result<()> {
    let g = gallery_with_empty_queue(db).await?;
    generate_video(&g).await?;
    let input = File::open(g.state.settings.source.join("Ada/clip.mp4"))?;
    let scratch = g.state.settings.cache.join("render-test");
    fs::create_dir_all(&scratch)?;
    let jpeg_profile = profiles::Profile {
        format: Format::Jpeg,
        quality: 80,
        revision: 1,
    };
    let jpeg_output = scratch.join("frame.jpg");
    render_video_frame(&input, &jpeg_profile, &jpeg_output, 0.0).await?;
    let jpeg = fs::read(&jpeg_output)?;
    assert!(jpeg.starts_with(&[0xff, 0xd8]));
    assert!(jpeg.ends_with(&[0xff, 0xd9]));

    let webp_profile = profiles::Profile {
        format: Format::Webp,
        quality: 85,
        revision: 1,
    };
    let fallback_output = scratch.join("fallback.webp");
    render_video_frame_with_fallback(&input, &webp_profile, &fallback_output, 999.0).await?;
    let fallback = fs::read(&fallback_output)?;
    assert!(fallback.starts_with(b"RIFF"));
    assert_eq!(fallback.get(8..12), Some(b"WEBP".as_slice()));
    Ok(())
}
