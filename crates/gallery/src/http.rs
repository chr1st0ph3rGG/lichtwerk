use crate::{State, catalog, media, scan, tag_media};
use anyhow::Result;
use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, Query, Request, State as AppState},
    http::{HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::Duration;
use subtle::ConstantTimeEq;
use tower::ServiceExt;
use tower_http::{
    services::{ServeDir, ServeFile},
    trace::TraceLayer,
};
use uuid::Uuid;

const SESSION: &str = "gallery_session";

struct Error(StatusCode, &'static str, &'static str);
type Api<T> = std::result::Result<T, Error>;

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let Self(status, code, message) = self;
        (status, Json(json!({ "code": code, "error": message }))).into_response()
    }
}

impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        match error {
            sqlx::Error::RowNotFound => Self(StatusCode::NOT_FOUND, "not_found", "Entry not found"),
            sqlx::Error::Database(ref cause) if cause.is_foreign_key_violation() => Self(
                StatusCode::BAD_REQUEST,
                "invalid_assignment",
                "The referenced assignment does not exist",
            ),
            _ => internal(error),
        }
    }
}

fn internal(error: impl std::fmt::Display) -> Error {
    tracing::error!(%error, "HTTP request failed");
    Error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal_error",
        "Internal error",
    )
}

fn unavailable() -> Error {
    Error(
        StatusCode::SERVICE_UNAVAILABLE,
        "source_unavailable",
        "The media file is currently unavailable",
    )
}

fn missing() -> Error {
    Error(StatusCode::NOT_FOUND, "not_found", "Entry not found")
}

fn bad_cursor() -> Error {
    Error(
        StatusCode::BAD_REQUEST,
        "invalid_cursor",
        "The page cursor does not belong to this list",
    )
}

/// Narrows the query cursor to the id its list accepts. A cursor issued by
/// another list is a client error rather than an empty page.
fn narrow<T>(
    cursor: Option<catalog::Cursor>,
    id: impl Fn(catalog::Cursor) -> Option<T>,
) -> Api<Option<T>> {
    match cursor {
        Some(cursor) => id(cursor).ok_or_else(bad_cursor).map(Some),
        None => Ok(None),
    }
}

pub(crate) fn router(state: State) -> Router {
    let protected = Router::new()
        .route("/session", get(session))
        .route("/logout", post(logout))
        .route("/media", get(list_media))
        .route("/media/labels", post(bulk_labels))
        .route("/albums", get(list_albums))
        .route("/people", post(create_person))
        .route("/options", get(options))
        .route("/tags", get(list_tags).post(create_tag))
        .route("/tags/{id}", get(tag).post(describe_tag))
        .route("/tags/{id}/cover", get(tag_cover).post(save_tag_cover))
        .route("/tags/{id}/cover/reset", post(reset_tag_cover))
        .route("/tags/{id}/order", post(order_tag))
        .route("/status", get(status))
        .route("/scan", post(start_scan))
        .route("/setup", post(complete_setup))
        .route("/failures", get(failures))
        .route("/retry-previews", post(retry_previews))
        .route("/{target}/{id}/label", get(labels).post(label))
        .route("/preview/{id}/{version}/{variant}", get(preview))
        .route("/original/{id}", get(original))
        // Clone the cheap Arc/PgPool-backed State handle because the auth
        // middleware and the router each take ownership of State.
        .route_layer(middleware::from_fn_with_state(state.clone(), authenticate));
    let api = protected
        .route("/login", post(login))
        .fallback(|| async { missing() })
        .layer(middleware::from_fn(protect_writes));
    let assets = ServeDir::new(&state.settings.web)
        .fallback(ServeFile::new(state.settings.web.join("index.html")));
    Router::new()
        .route("/health", get(|| async { StatusCode::NO_CONTENT }))
        .nest("/api", api)
        .fallback_service(assets)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

pub async fn run(state: State, bind: &str) -> Result<()> {
    let router = router(state);
    let listener = tokio::net::TcpListener::bind(bind).await?;
    tracing::info!(%bind, "Gallery is ready");
    axum::serve(listener, router).await?;
    Ok(())
}

async fn protect_writes(request: Request, next: Next) -> Api<Response> {
    if !matches!(*request.method(), Method::GET | Method::HEAD)
        && request
            .headers()
            .get("x-gallery-request")
            .is_none_or(|value| value != "1")
    {
        return Err(Error(
            StatusCode::FORBIDDEN,
            "forbidden_request",
            "Invalid request",
        ));
    }
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("private, no-store"));
    Ok(response)
}

fn session_token(request: &Request) -> Option<&str> {
    request
        .headers()
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .filter_map(|part| part.trim().split_once('='))
        .find_map(|(name, token)| (name == SESSION && token.len() == 64).then_some(token))
}

async fn authenticate(
    AppState(state): AppState<State>,
    request: Request,
    next: Next,
) -> Api<Response> {
    if state.settings.password.is_none() {
        return Ok(next.run(request).await);
    }
    let denied = || {
        Error(
            StatusCode::UNAUTHORIZED,
            "sign_in_required",
            "Sign in to continue",
        )
    };
    let token = session_token(&request).ok_or_else(denied)?;
    let digest = Sha256::digest(token.as_bytes()).to_vec();
    // The database reports EXISTS as nullable, so a NULL result counts as invalid.
    let valid = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE token=$1 AND expires_at>now())",
        digest
    )
    .fetch_one(&state.db)
    .await?
    .unwrap_or(false);
    if !valid {
        return Err(denied());
    }
    Ok(next.run(request).await)
}

#[derive(Deserialize)]
struct Credentials {
    password: String,
}

fn cookie(token: &str, seconds: u32, secure: bool) -> Api<HeaderValue> {
    let secure = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{SESSION}={token}; Path=/; Max-Age={seconds}; HttpOnly; SameSite=Strict{secure}"
    ))
    .map_err(internal)
}

async fn login(
    AppState(state): AppState<State>,
    Json(credentials): Json<Credentials>,
) -> Api<Response> {
    let Some(password) = state.settings.password.as_ref() else {
        return Ok(session_body(false).into_response());
    };
    let digest = Sha256::digest(credentials.password.as_bytes());
    if !bool::from(digest.as_slice().ct_eq(password)) {
        tokio::time::sleep(Duration::from_millis(650)).await;
        return Err(Error(
            StatusCode::UNAUTHORIZED,
            "invalid_password",
            "Incorrect password",
        ));
    }
    let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let digest = Sha256::digest(token.as_bytes()).to_vec();
    sqlx::query!(
        "WITH expired AS (DELETE FROM sessions WHERE expires_at<=now())
         INSERT INTO sessions(token,expires_at) VALUES($1,now()+interval '7 days')",
        digest
    )
    .execute(&state.db)
    .await?;
    Ok((
        [(
            header::SET_COOKIE,
            cookie(&token, 604800, state.settings.secure_cookie)?,
        )],
        session_body(true),
    )
        .into_response())
}

fn session_body(auth_required: bool) -> Json<Value> {
    Json(json!({"authenticated":true,"auth_required":auth_required}))
}

async fn session(AppState(state): AppState<State>) -> Json<Value> {
    session_body(state.settings.password.is_some())
}

async fn logout(AppState(state): AppState<State>, request: Request) -> Api<Response> {
    if state.settings.password.is_none() {
        return Ok(session_body(false).into_response());
    }
    if let Some(token) = session_token(&request) {
        sqlx::query!(
            "DELETE FROM sessions WHERE token=$1",
            Sha256::digest(token.as_bytes()).to_vec()
        )
        .execute(&state.db)
        .await?;
    }
    Ok((
        [(
            header::SET_COOKIE,
            cookie("", 0, state.settings.secure_cookie)?,
        )],
        Json(json!({"authenticated":false})),
    )
        .into_response())
}

async fn list_media(
    AppState(state): AppState<State>,
    Query(filter): Query<catalog::Filter>,
) -> Api<Json<catalog::Page<catalog::Asset>>> {
    let before = narrow(filter.before, catalog::Cursor::media_id)?;
    Ok(Json(catalog::media(&state, filter, before).await?))
}

async fn list_albums(
    AppState(state): AppState<State>,
    Query(filter): Query<catalog::Filter>,
) -> Api<Json<catalog::Page<catalog::Album>>> {
    let before = narrow(filter.before, catalog::Cursor::into_album_page)?;
    Ok(Json(catalog::albums(&state, filter, before).await?))
}

async fn list_tags(
    AppState(state): AppState<State>,
    Query(filter): Query<catalog::Filter>,
) -> Api<Json<catalog::Page<catalog::DirectoryEntry>>> {
    let before = narrow(filter.before, catalog::Cursor::tag_id)?;
    Ok(Json(catalog::directory(&state, filter, before).await?))
}

async fn options(
    AppState(state): AppState<State>,
    Query(filter): Query<catalog::Filter>,
) -> Api<Json<catalog::Options>> {
    Ok(Json(catalog::options(&state, filter).await?))
}

#[derive(Deserialize)]
struct NewPerson {
    name: String,
}

async fn create_person(
    AppState(state): AppState<State>,
    Json(person): Json<NewPerson>,
) -> Api<Json<catalog::Term>> {
    let name = person.name.trim();
    if name.is_empty() || name.chars().count() > 120 || name.chars().any(char::is_control) {
        return Err(Error(
            StatusCode::BAD_REQUEST,
            "invalid_person_name",
            "Person names must contain 1 to 120 characters",
        ));
    }
    Ok(Json(catalog::create_person(&state, name).await?))
}

async fn create_tag(
    AppState(state): AppState<State>,
    Json(input): Json<NewPerson>,
) -> Api<Json<catalog::Term>> {
    let (namespace, name) = catalog::tag_parts(&input.name).ok_or(Error(
        StatusCode::BAD_REQUEST,
        "invalid_tag",
        "Enter a tag name or namespace::name",
    ))?;
    Ok(Json(catalog::create_tag(&state, &namespace, name).await?))
}

async fn tag(AppState(state): AppState<State>, Path(id): Path<i64>) -> Api<Json<catalog::Term>> {
    Ok(Json(catalog::get_tag(&state, id).await?))
}

#[derive(Deserialize)]
struct Description {
    description: Option<String>,
}

async fn describe_tag(
    AppState(state): AppState<State>,
    Path(id): Path<i64>,
    Json(input): Json<Description>,
) -> Api<Json<catalog::Term>> {
    let description = catalog::normalize_description(
        input.description.as_deref().unwrap_or_default(),
    )
    .ok_or(Error(
        StatusCode::BAD_REQUEST,
        "invalid_description",
        "Descriptions may contain up to 4,000 characters and cannot contain null bytes",
    ))?;
    let description = (!description.is_empty()).then_some(description);
    Ok(Json(catalog::describe(&state, id, description).await?))
}

async fn tag_cover(
    AppState(state): AppState<State>,
    Path(id): Path<i64>,
    request: Request,
) -> Api<Response> {
    catalog::get_tag(&state, id).await?;
    if let Some(cover) = tag_media::stored_cover(&state, id).await?
        && let Some(bytes) = cover.image
    {
        let from_catalog = cover.selected_media_id.is_some();
        if !from_catalog || scan::check_source(&state).await.is_ok() {
            return Ok((
                [
                    (header::CONTENT_TYPE, "image/jpeg"),
                    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                ],
                bytes,
            )
                .into_response());
        }
    }
    let Some((media_id, version)) = tag_media::automatic_cover(&state, id).await? else {
        return Err(missing());
    };
    let mut response = preview(
        AppState(state),
        Path((media_id, version, "grid".into())),
        request,
    )
    .await?;
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    Ok(response)
}

#[derive(Deserialize)]
struct CoverQuery {
    media_id: Option<i64>,
    crop: Option<String>,
}

async fn save_tag_cover(
    AppState(state): AppState<State>,
    Path(id): Path<i64>,
    Query(selection): Query<CoverQuery>,
    bytes: Bytes,
) -> Api<Json<Value>> {
    catalog::get_tag(&state, id).await?;
    if !tag_media::valid_cover_jpeg(&bytes) {
        return Err(Error(
            StatusCode::BAD_REQUEST,
            "invalid_cover",
            "Choose a JPEG thumbnail up to 1 MiB",
        ));
    }
    if let Some(media_id) = selection.media_id {
        let asset = media::source(&state, media_id)
            .await?
            .filter(|asset| asset.kind == "image");
        if asset.is_none() {
            return Err(missing());
        }
    }
    let crop = selection
        .crop
        .as_deref()
        .map(serde_json::from_str::<[u16; 4]>)
        .transpose()
        .map_err(|_| Error(StatusCode::BAD_REQUEST, "invalid_cover", "Invalid crop"))?;
    if crop.is_some_and(|[x, y, width, height]| {
        width == 0
            || height == 0
            || u32::from(x) + u32::from(width) > 1000
            || u32::from(y) + u32::from(height) > 1000
    }) {
        return Err(Error(
            StatusCode::BAD_REQUEST,
            "invalid_cover",
            "Invalid crop",
        ));
    }
    tag_media::save_cover(
        &state,
        id,
        &bytes,
        selection.media_id,
        crop.map(|crop| json!(crop)),
    )
    .await?;
    Ok(Json(json!({"saved":true})))
}

async fn reset_tag_cover(
    AppState(state): AppState<State>,
    Path(id): Path<i64>,
) -> Api<Json<Value>> {
    tag_media::reset_cover(&state, id).await?;
    Ok(Json(json!({"saved":true})))
}

#[derive(Deserialize)]
struct TagOrder {
    media_id: Option<i64>,
    direction: Option<i8>,
}

async fn order_tag(
    AppState(state): AppState<State>,
    Path(id): Path<i64>,
    Json(order): Json<TagOrder>,
) -> Api<Json<catalog::Term>> {
    match (order.media_id, order.direction) {
        (None, None) => tag_media::reset_order(&state, id).await?,
        (Some(media_id), Some(direction @ (-1 | 1))) => {
            tag_media::move_item(&state, id, media_id, direction).await?
        }
        _ => {
            return Err(Error(
                StatusCode::BAD_REQUEST,
                "invalid_order",
                "Choose a valid move",
            ));
        }
    }
    Ok(Json(catalog::get_tag(&state, id).await?))
}

async fn status(AppState(state): AppState<State>) -> Api<Json<Value>> {
    Ok(Json(scan::status(&state).await.map_err(internal)?))
}

async fn complete_setup(AppState(state): AppState<State>) -> Api<Json<Value>> {
    let mounts = scan::setup_mounts(&state).await.map_err(|error| {
        if let Some(error) = error.downcast_ref::<sqlx::Error>() {
            return internal(error);
        }
        Error(
            StatusCode::CONFLICT,
            "setup_source_unavailable",
            "Check that the media directories are mounted and readable before starting the first scan",
        )
    })?;
    scan::complete_setup(&state, &mounts).await?;
    Ok(Json(json!({"setup_complete": true})))
}

async fn start_scan(AppState(state): AppState<State>) -> Api<Json<Value>> {
    if !scan::is_configured(&state.db).await? {
        return Err(Error(
            StatusCode::CONFLICT,
            "setup_required",
            "Complete initial setup before scanning",
        ));
    }
    Ok(Json(json!({"id":scan::queue(&state.db).await?})))
}

async fn failures(AppState(state): AppState<State>) -> Api<Json<Value>> {
    let rows = sqlx::query!(
        "SELECT m.name,p.variant,p.error FROM previews p JOIN media m ON m.id=p.media_id AND m.available
         WHERE p.attempts>=3 ORDER BY p.next_at DESC LIMIT 50"
    )
    .fetch_all(&state.db)
    .await?;
    let entries: Vec<(String, String, Option<String>)> = rows
        .into_iter()
        .map(|row| (row.name, row.variant, row.error))
        .collect();
    Ok(Json(json!(entries)))
}

async fn retry_previews(AppState(state): AppState<State>) -> Api<Json<Value>> {
    let updated =
        sqlx::query!("UPDATE previews SET attempts=0,next_at=now(),error=NULL WHERE attempts>=3")
            .execute(&state.db)
            .await?
            .rows_affected();
    Ok(Json(json!({ "queued": updated })))
}

fn target(value: &str) -> Api<catalog::Target> {
    match value {
        "asset" => Ok(catalog::Target::Asset),
        "album" => Ok(catalog::Target::Album),
        _ => Err(missing()),
    }
}

async fn labels(
    AppState(state): AppState<State>,
    Path((kind, id)): Path<(String, i64)>,
) -> Api<Json<catalog::Labels>> {
    Ok(Json(catalog::labels(&state, target(&kind)?, id).await?))
}

async fn label(
    AppState(state): AppState<State>,
    Path((kind, id)): Path<(String, i64)>,
    Json(label): Json<catalog::Label>,
) -> Api<Json<catalog::Labels>> {
    if label
        .tag
        .as_deref()
        .is_some_and(|tag| catalog::tag_parts(tag).is_none())
    {
        return Err(Error(
            StatusCode::BAD_REQUEST,
            "invalid_tag",
            "Enter a tag name or namespace::name",
        ));
    }
    Ok(Json(
        catalog::label(&state, target(&kind)?, id, label).await?,
    ))
}

#[derive(Deserialize)]
struct BulkLabels {
    media_ids: Vec<i64>,
    #[serde(default)]
    tag_ids: Vec<i64>,
    new_tag: Option<String>,
    #[serde(default)]
    remove: bool,
}

async fn bulk_labels(
    AppState(state): AppState<State>,
    Json(mut input): Json<BulkLabels>,
) -> Api<Json<Value>> {
    input.media_ids.sort_unstable();
    input.media_ids.dedup();
    input.tag_ids.sort_unstable();
    input.tag_ids.dedup();
    let tag_count = input.tag_ids.len() + usize::from(input.new_tag.is_some());
    if input.media_ids.is_empty() || tag_count == 0 || (input.remove && input.new_tag.is_some()) {
        return Err(Error(
            StatusCode::BAD_REQUEST,
            "invalid_bulk_selection",
            "Select media and tags for this action",
        ));
    }
    if input.media_ids.len() > 10_000 || input.media_ids.len().saturating_mul(tag_count) > 100_000 {
        return Err(Error(
            StatusCode::BAD_REQUEST,
            "bulk_selection_too_large",
            "Select fewer media or tags and try again",
        ));
    }
    let new_tag = input
        .new_tag
        .as_deref()
        .map(|name| {
            catalog::tag_parts(name).ok_or(Error(
                StatusCode::BAD_REQUEST,
                "invalid_tag",
                "Enter a tag name or namespace::name",
            ))
        })
        .transpose()?;
    let changed = catalog::bulk_label(
        &state,
        &input.media_ids,
        input.tag_ids,
        new_tag
            .as_ref()
            .map(|(namespace, name)| (namespace.as_str(), *name)),
        input.remove,
    )
    .await?;
    Ok(Json(json!({ "changed": changed })))
}

async fn preview(
    AppState(state): AppState<State>,
    Path((id, version, variant)): Path<(i64, i64, String)>,
    request: Request,
) -> Api<Response> {
    let video_frame = media::video_frame_index(&variant).is_some();
    if !video_frame && !matches!(variant.as_str(), "grid" | "large") {
        return Err(missing());
    }
    let source = media::source(&state, id)
        .await?
        .filter(|source| source.version == version)
        .ok_or_else(missing)?;
    if (source.kind == "video" && variant == "large") || (source.kind != "video" && video_frame) {
        return Err(missing());
    }
    let path = match media::preview(&state, id, version, &variant)
        .await
        .map_err(internal)?
    {
        media::Preview::Ready(path) => path,
        media::Preview::Pending => {
            return Ok((
                StatusCode::ACCEPTED,
                [(header::RETRY_AFTER, "3")],
                Json(json!({"state":"queued"})),
            )
                .into_response());
        }
        media::Preview::Failed => {
            return Err(Error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "preview_failed",
                "Could not generate the preview",
            ));
        }
    };
    let mut response = ServeFile::new(path)
        .oneshot(request)
        .await
        .map_err(internal)?
        .into_response();
    if source.kind == "video" && matches!(variant.as_str(), "video-start" | "grid") {
        // The worker can store video_metadata between our first source read
        // and publishing the preview, so read it once more before giving up.
        let metadata = match source.video_metadata {
            Some(metadata) => Some(metadata),
            None => media::source(&state, id)
                .await?
                .filter(|source| source.version == version)
                .and_then(|source| source.video_metadata),
        };
        if let Some(duration) = metadata.as_ref().and_then(media::video_duration)
            && let Ok(value) = HeaderValue::from_str(&duration.to_string())
        {
            response.headers_mut().insert("x-video-duration", value);
        }
    }
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );
    Ok(response)
}

#[derive(Deserialize)]
struct OriginalQuery {
    #[serde(default)]
    download: bool,
}

async fn original(
    AppState(state): AppState<State>,
    Path(id): Path<i64>,
    Query(query): Query<OriginalQuery>,
    request: Request,
) -> Api<Response> {
    let source = media::source(&state, id).await?.ok_or_else(missing)?;
    scan::check_media_source(&state, &source.path)
        .await
        .map_err(|_| unavailable())?;
    let path = scan::safe_path(&state, &source.path)
        .await
        .map_err(|_| unavailable())?;
    if !tokio::fs::metadata(&path)
        .await
        .is_ok_and(|metadata| metadata.is_file())
    {
        return Err(unavailable());
    }
    let filename = path.file_name().unwrap_or_default().to_string_lossy();
    let quoted = filename
        .as_bytes()
        .iter()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_' | b'-' => {
                char::from(*byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect::<String>();
    let mut response = ServeFile::new(&path)
        .oneshot(request)
        .await
        .map_err(internal)?
        .into_response();
    let disposition = if query.download {
        "attachment"
    } else {
        "inline"
    };
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("{disposition}; filename*=UTF-8''{quoted}"))
            .map_err(internal)?,
    );
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok(response)
}
