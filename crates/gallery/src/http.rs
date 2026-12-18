use crate::{State, catalog, media, scan};
use anyhow::Result;
use axum::{
    Json, Router,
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
        "The NAS file is currently unavailable",
    )
}

fn missing() -> Error {
    Error(StatusCode::NOT_FOUND, "not_found", "Entry not found")
}

pub async fn run(state: State) -> Result<()> {
    let protected = Router::new()
        .route("/session", get(session))
        .route("/logout", post(logout))
        .route("/media", get(list_media))
        .route("/albums", get(list_albums))
        .route("/models", post(create_model))
        .route("/options", get(options))
        .route("/status", get(status))
        .route("/scan", post(start_scan))
        .route("/failures", get(failures))
        .route("/retry-previews", post(retry_previews))
        .route("/{target}/{id}/label", get(labels).post(label))
        .route("/preview/{id}/{version}/{variant}", get(preview))
        .route("/original/{id}", get(original))
        .route_layer(middleware::from_fn_with_state(state.clone(), authenticate));
    let api = protected
        .route("/login", post(login))
        .fallback(|| async { missing() })
        .layer(middleware::from_fn(protect_writes));
    let web = state.settings.web.clone();
    let router = Router::new()
        .route("/health", get(|| async { StatusCode::NO_CONTENT }))
        .nest("/api", api)
        .fallback_service(ServeDir::new(&web).fallback(ServeFile::new(web.join("index.html"))))
        .layer(TraceLayer::new_for_http())
        .with_state(state);
    let bind = crate::setting("GALLERY_BIND", "0.0.0.0:3000");
    let listener = tokio::net::TcpListener::bind(&bind).await?;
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
    let denied = || {
        Error(
            StatusCode::UNAUTHORIZED,
            "sign_in_required",
            "Sign in to continue",
        )
    };
    let token = session_token(&request).ok_or_else(denied)?;
    let digest = Sha256::digest(token.as_bytes()).to_vec();
    let valid: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE token=$1 AND expires_at>now())",
    )
    .bind(digest)
    .fetch_one(&state.db)
    .await?;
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
    let digest = Sha256::digest(credentials.password.as_bytes());
    if !bool::from(digest.as_slice().ct_eq(&state.settings.password)) {
        tokio::time::sleep(Duration::from_millis(650)).await;
        return Err(Error(
            StatusCode::UNAUTHORIZED,
            "invalid_password",
            "Incorrect password",
        ));
    }
    let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let digest = Sha256::digest(token.as_bytes()).to_vec();
    sqlx::query(
        "WITH expired AS (DELETE FROM sessions WHERE expires_at<=now())
         INSERT INTO sessions(token,expires_at) VALUES($1,now()+interval '7 days')",
    )
    .bind(digest)
    .execute(&state.db)
    .await?;
    Ok((
        [(
            header::SET_COOKIE,
            cookie(&token, 604800, state.settings.secure_cookie)?,
        )],
        Json(json!({"authenticated":true})),
    )
        .into_response())
}

async fn session() -> Json<Value> {
    Json(json!({"authenticated":true}))
}

async fn logout(AppState(state): AppState<State>, request: Request) -> Api<Response> {
    if let Some(token) = session_token(&request) {
        sqlx::query("DELETE FROM sessions WHERE token=$1")
            .bind(Sha256::digest(token.as_bytes()).to_vec())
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
    Ok(Json(catalog::media(&state, filter).await?))
}

async fn list_albums(
    AppState(state): AppState<State>,
    Query(filter): Query<catalog::Filter>,
) -> Api<Json<catalog::Page<catalog::Album>>> {
    Ok(Json(catalog::albums(&state, filter).await?))
}

async fn options(
    AppState(state): AppState<State>,
    Query(filter): Query<catalog::Filter>,
) -> Api<Json<catalog::Options>> {
    Ok(Json(catalog::options(&state, filter).await?))
}

#[derive(Deserialize)]
struct NewModel {
    name: String,
}

async fn create_model(
    AppState(state): AppState<State>,
    Json(model): Json<NewModel>,
) -> Api<Json<catalog::Term>> {
    let name = model.name.trim();
    if name.is_empty() || name.chars().count() > 120 || name.chars().any(char::is_control) {
        return Err(Error(
            StatusCode::BAD_REQUEST,
            "invalid_model_name",
            "Model names must contain 1 to 120 characters",
        ));
    }
    Ok(Json(catalog::create_model(&state, name).await?))
}

async fn status(AppState(state): AppState<State>) -> Api<Json<Value>> {
    Ok(Json(scan::status(&state).await.map_err(internal)?))
}

async fn start_scan(AppState(state): AppState<State>) -> Api<Json<Value>> {
    Ok(Json(
        json!({"id":scan::queue(&state).await.map_err(internal)?}),
    ))
}

async fn failures(AppState(state): AppState<State>) -> Api<Json<Value>> {
    let entries: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT m.name,p.variant,p.error FROM previews p JOIN media m ON m.id=p.media_id AND m.available
         WHERE p.attempts>=3 ORDER BY p.next_at DESC LIMIT 50",
    ).fetch_all(&state.db).await?;
    Ok(Json(json!(entries)))
}

async fn retry_previews(AppState(state): AppState<State>) -> Api<Json<Value>> {
    let updated =
        sqlx::query("UPDATE previews SET attempts=0,next_at=now(),error=NULL WHERE attempts>=3")
            .execute(&state.db)
            .await?
            .rows_affected();
    Ok(Json(json!({"queued":updated})))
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
    if label.tag.as_ref().is_some_and(|tag| {
        tag.trim().is_empty() || tag.chars().count() > 80 || tag.chars().any(char::is_control)
    }) {
        return Err(Error(
            StatusCode::BAD_REQUEST,
            "invalid_tag",
            "Tags must contain 1 to 80 characters",
        ));
    }
    Ok(Json(
        catalog::label(&state, target(&kind)?, id, label).await?,
    ))
}

async fn preview(
    AppState(state): AppState<State>,
    Path((id, version, variant)): Path<(i64, i64, String)>,
    request: Request,
) -> Api<Response> {
    if !matches!(variant.as_str(), "grid" | "large") {
        return Err(missing());
    }
    let source = media::source(&state, id)
        .await?
        .filter(|source| source.version == version)
        .ok_or_else(missing)?;
    if source.kind == "video" && variant == "large" {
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
    scan::check_source(&state)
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
