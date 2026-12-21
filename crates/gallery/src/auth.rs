use crate::{
    State,
    http::{Api, Error, internal},
};
use axum::{
    Json,
    extract::{Request, State as AppState},
    http::{HeaderValue, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::Duration;
use subtle::ConstantTimeEq;
use uuid::Uuid;

const SESSION: &str = "gallery_session";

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

pub(super) async fn authenticate(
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
pub(super) struct Credentials {
    password: String,
}

fn cookie(token: &str, seconds: u32, secure: bool) -> Api<HeaderValue> {
    let secure = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{SESSION}={token}; Path=/; Max-Age={seconds}; HttpOnly; SameSite=Strict{secure}"
    ))
    .map_err(internal)
}

pub(super) async fn login(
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

pub(super) async fn session(AppState(state): AppState<State>) -> Json<Value> {
    session_body(state.settings.password.is_some())
}

pub(super) async fn logout(AppState(state): AppState<State>, request: Request) -> Api<Response> {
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
