use crate::{
    State,
    http::{Api, Error, internal},
};
use anyhow::Context;
use argon2::{
    Argon2,
    password_hash::{
        PasswordHashString, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng,
    },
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
use tokio::sync::Semaphore;
use uuid::Uuid;

const SESSION: &str = "gallery_session";
static PASSWORD_CHECKS: Semaphore = Semaphore::const_new(2);

pub(super) fn hash_password(password: &str) -> anyhow::Result<PasswordHashString> {
    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .context("Could not hash the gallery admin password")?;
    Ok(hash.serialize())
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
    let password = password.clone();
    let permit = PASSWORD_CHECKS.acquire().await.map_err(internal)?;
    // Keep the permit until the blocking work finishes, even if the request is cancelled.
    let valid = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        Argon2::default()
            .verify_password(credentials.password.as_bytes(), &password.password_hash())
            .is_ok()
    })
    .await
    .map_err(internal)?;
    if !valid {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admin_password_hashes_use_argon2id_and_unique_salts() -> anyhow::Result<()> {
        let password = Uuid::new_v4().to_string();
        let first = hash_password(&password)?;
        let second = hash_password(&password)?;
        let first = first.password_hash();
        let second = second.password_hash();

        assert_eq!(first.algorithm, argon2::Algorithm::Argon2id.ident());
        assert_ne!(first.salt, second.salt);
        Ok(())
    }
}
