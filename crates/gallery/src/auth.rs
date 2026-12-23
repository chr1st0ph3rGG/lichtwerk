use crate::{
    State,
    http::{Api, Error, internal},
};
use anyhow::{Context, ensure};
use argon2::{
    Argon2,
    password_hash::{
        PasswordHashString, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng,
    },
};
use axum::{
    Json,
    extract::{ConnectInfo, Request, State as AppState},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;
use uuid::Uuid;

const SESSION: &str = "gallery_session";
const MAX_FAILED_ATTEMPTS: u32 = 5;
const FAILURE_WINDOW: Duration = Duration::from_secs(15 * 60);
const FAILED_LOGIN_DELAY: Duration = Duration::from_millis(650);
const BUSY_RETRY: Duration = Duration::from_secs(1);
const MAX_TRACKED_CLIENTS: usize = 10_000;
static PASSWORD_CHECKS: Semaphore = Semaphore::const_new(2);

pub(super) fn hash_password(password: &str) -> anyhow::Result<PasswordHashString> {
    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .context("Could not hash the gallery admin password")?;
    Ok(hash.serialize())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TrustedNetwork {
    network: IpAddr,
    prefix: u8,
}

impl TrustedNetwork {
    fn contains(&self, ip: IpAddr) -> bool {
        match (self.network, canonical_ip(ip)) {
            (IpAddr::V4(network), IpAddr::V4(ip)) => {
                let mask = ipv4_mask(self.prefix);
                u32::from(ip) & mask == u32::from(network)
            }
            (IpAddr::V6(network), IpAddr::V6(ip)) => {
                let mask = ipv6_mask(self.prefix);
                u128::from(ip) & mask == u128::from(network)
            }
            _ => false,
        }
    }
}

pub(crate) fn parse_trusted_proxies(value: &str) -> anyhow::Result<Vec<TrustedNetwork>> {
    let mut networks = Vec::new();
    for token in value
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        let (address, prefix) = match token.split_once('/') {
            Some((address, prefix)) => (
                address.trim(),
                Some(
                    prefix
                        .trim()
                        .parse::<u8>()
                        .with_context(|| format!("Invalid trusted proxy prefix in {token}"))?,
                ),
            ),
            None => (token, None),
        };
        let address: IpAddr = address
            .parse()
            .with_context(|| format!("Invalid trusted proxy address in {token}"))?;
        let max = match address {
            IpAddr::V4(_) => 32,
            IpAddr::V6(_) => 128,
        };
        let prefix = prefix.unwrap_or(max);
        ensure!(prefix <= max, "Invalid trusted proxy prefix in {token}");
        let network = match address {
            IpAddr::V4(ip) => IpAddr::V4(Ipv4Addr::from(u32::from(ip) & ipv4_mask(prefix))),
            IpAddr::V6(ip) => IpAddr::V6(Ipv6Addr::from(u128::from(ip) & ipv6_mask(prefix))),
        };
        networks.push(TrustedNetwork { network, prefix });
    }
    Ok(networks)
}

fn ipv4_mask(prefix: u8) -> u32 {
    if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - u32::from(prefix))
    }
}

fn ipv6_mask(prefix: u8) -> u128 {
    if prefix == 0 {
        0
    } else {
        u128::MAX << (128 - u32::from(prefix))
    }
}

fn canonical_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(ip) => ip.to_ipv4_mapped().map_or(IpAddr::V6(ip), IpAddr::V4),
        ip => ip,
    }
}

fn client_ip(peer: IpAddr, headers: &HeaderMap, trusted: &[TrustedNetwork]) -> IpAddr {
    let peer = canonical_ip(peer);
    if !trusted.iter().any(|network| network.contains(peer)) {
        return peer;
    }
    let forwarded: Vec<IpAddr> = headers
        .get_all("x-forwarded-for")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .filter_map(|part| part.trim().parse::<IpAddr>().ok())
        .map(canonical_ip)
        .collect();
    for address in forwarded.iter().rev() {
        if !trusted.iter().any(|network| network.contains(*address)) {
            return *address;
        }
    }
    forwarded.first().copied().unwrap_or(peer)
}

struct ClientEntry {
    failures: u32,
    window_start: Option<Instant>,
    in_flight: bool,
    last_seen: Instant,
}

#[derive(Clone, Default)]
pub(super) struct LoginLimiter {
    clients: Arc<Mutex<HashMap<IpAddr, ClientEntry>>>,
}

impl LoginLimiter {
    fn state(&self) -> MutexGuard<'_, HashMap<IpAddr, ClientEntry>> {
        self.clients
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn start_attempt(&self, client: IpAddr, now: Instant) -> Result<Attempt, Duration> {
        let mut clients = self.state();
        expire_clients(&mut clients, now);
        if let Some(entry) = clients.get_mut(&client) {
            if entry.in_flight {
                return Err(BUSY_RETRY);
            }
            if entry.failures >= MAX_FAILED_ATTEMPTS {
                let wait = entry
                    .window_start
                    .map(|start| (start + FAILURE_WINDOW).saturating_duration_since(now))
                    .unwrap_or(FAILURE_WINDOW);
                return Err(wait.max(Duration::from_secs(1)));
            }
            entry.in_flight = true;
            entry.last_seen = now;
        } else {
            if clients.len() >= MAX_TRACKED_CLIENTS && !evict_oldest(&mut clients) {
                return Err(BUSY_RETRY);
            }
            clients.insert(
                client,
                ClientEntry {
                    failures: 0,
                    window_start: None,
                    in_flight: true,
                    last_seen: now,
                },
            );
        }
        Ok(Attempt {
            limiter: self.clone(),
            client,
        })
    }

    #[cfg(test)]
    fn tracked_clients(&self) -> usize {
        self.state().len()
    }
}

fn expire_clients(clients: &mut HashMap<IpAddr, ClientEntry>, now: Instant) {
    clients.retain(|_, entry| {
        if entry.in_flight {
            return true;
        }
        entry.failures > 0
            && entry
                .window_start
                .is_some_and(|start| now.saturating_duration_since(start) < FAILURE_WINDOW)
    });
}

fn evict_oldest(clients: &mut HashMap<IpAddr, ClientEntry>) -> bool {
    let Some(client) = clients
        .iter()
        .filter(|(_, entry)| !entry.in_flight)
        .min_by_key(|(_, entry)| entry.last_seen)
        .map(|(client, _)| *client)
    else {
        return false;
    };
    clients.remove(&client);
    true
}

struct Attempt {
    limiter: LoginLimiter,
    client: IpAddr,
}

impl Attempt {
    fn fail(&self, now: Instant) {
        let mut clients = self.limiter.state();
        if let Some(entry) = clients.get_mut(&self.client) {
            entry.window_start.get_or_insert(now);
            entry.failures = entry.failures.saturating_add(1);
            entry.last_seen = now;
        }
    }

    fn succeed(&self) {
        self.limiter.state().remove(&self.client);
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        let mut clients = self.limiter.state();
        let remove = if let Some(entry) = clients.get_mut(&self.client) {
            entry.in_flight = false;
            entry.failures == 0
        } else {
            false
        };
        if remove {
            clients.remove(&self.client);
        }
    }
}

fn too_many_attempts(retry_after: Duration) -> Response {
    let seconds = (retry_after.as_secs() + u64::from(retry_after.subsec_nanos() > 0)).max(1);
    let mut response = (
        StatusCode::TOO_MANY_REQUESTS,
        Json(json!({
            "code": "too_many_attempts",
            "error": "Too many sign-in attempts. Try again later.",
        })),
    )
        .into_response();
    if let Ok(value) = HeaderValue::from_str(&seconds.to_string()) {
        response.headers_mut().insert(header::RETRY_AFTER, value);
    }
    response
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
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(credentials): Json<Credentials>,
) -> Api<Response> {
    let Some(password) = state.settings.password.as_ref() else {
        return Ok(session_body(false).into_response());
    };
    let client = client_ip(peer.ip(), &headers, &state.settings.trusted_proxies);
    let attempt = match state.login.start_attempt(client, Instant::now()) {
        Ok(attempt) => attempt,
        Err(retry_after) => return Ok(too_many_attempts(retry_after)),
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
        attempt.fail(Instant::now());
        tokio::time::sleep(FAILED_LOGIN_DELAY).await;
        return Err(Error(
            StatusCode::UNAUTHORIZED,
            "invalid_password",
            "Incorrect password",
        ));
    }
    attempt.succeed();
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

    fn client(last: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(192, 0, 2, last))
    }

    fn fail_attempts(limiter: &LoginLimiter, client: IpAddr, now: Instant, count: u32) {
        for _ in 0..count {
            let attempt = limiter.start_attempt(client, now).expect("attempt allowed");
            attempt.fail(now);
        }
    }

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

    #[test]
    fn failed_logins_are_limited_per_client() {
        let limiter = LoginLimiter::default();
        let now = Instant::now();
        let blocked = client(1);
        let other = client(2);
        fail_attempts(&limiter, blocked, now, MAX_FAILED_ATTEMPTS);

        let wait = limiter
            .start_attempt(blocked, now)
            .err()
            .expect("client is limited");
        assert_eq!(wait, FAILURE_WINDOW);

        let attempt = limiter
            .start_attempt(other, now)
            .expect("other client allowed");
        attempt.succeed();
    }

    #[test]
    fn a_client_cannot_run_concurrent_password_checks() {
        let limiter = LoginLimiter::default();
        let now = Instant::now();
        let attempt = limiter
            .start_attempt(client(1), now)
            .expect("first allowed");
        assert_eq!(
            limiter.start_attempt(client(1), now).err(),
            Some(BUSY_RETRY)
        );
        let other = limiter
            .start_attempt(client(2), now)
            .expect("other allowed");
        drop(other);
        drop(attempt);
        assert!(limiter.start_attempt(client(1), now).is_ok());
    }

    #[test]
    fn success_clears_failures_and_window_expiry_resets_the_limit() {
        let limiter = LoginLimiter::default();
        let now = Instant::now();
        let target = client(1);
        fail_attempts(&limiter, target, now, MAX_FAILED_ATTEMPTS - 1);
        let attempt = limiter
            .start_attempt(target, now)
            .expect("last try allowed");
        attempt.succeed();
        assert_eq!(limiter.tracked_clients(), 0);
        assert!(limiter.start_attempt(target, now).is_ok());

        fail_attempts(&limiter, target, now, MAX_FAILED_ATTEMPTS);
        assert!(limiter.start_attempt(target, now).is_err());
        let later = now + FAILURE_WINDOW + Duration::from_secs(1);
        let attempt = limiter.start_attempt(target, later).expect("window reset");
        drop(attempt);
        assert_eq!(limiter.tracked_clients(), 0);
    }

    #[test]
    fn tracked_clients_are_pruned_and_capped() {
        let limiter = LoginLimiter::default();
        let now = Instant::now();
        let attempt = limiter.start_attempt(client(1), now).expect("allowed");
        attempt.fail(now);
        drop(attempt);
        let later = now + FAILURE_WINDOW + Duration::from_secs(1);
        let attempt = limiter.start_attempt(client(2), later).expect("allowed");
        assert_eq!(limiter.tracked_clients(), 1);
        drop(attempt);

        for index in 0..MAX_TRACKED_CLIENTS {
            let client = IpAddr::V4(Ipv4Addr::from(0x0a00_0000 + index as u32));
            let attempt = limiter.start_attempt(client, later).expect("allowed");
            attempt.fail(later);
        }
        assert_eq!(limiter.tracked_clients(), MAX_TRACKED_CLIENTS);
        let extra = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 1));
        let attempt = limiter.start_attempt(extra, later).expect("evicted");
        assert_eq!(limiter.tracked_clients(), MAX_TRACKED_CLIENTS);
        drop(attempt);
    }

    #[test]
    fn full_tracker_rejects_attempts_while_all_entries_are_in_flight() {
        let limiter = LoginLimiter::default();
        let now = Instant::now();
        let mut attempts = Vec::new();
        for index in 0..MAX_TRACKED_CLIENTS {
            let client = IpAddr::V4(Ipv4Addr::from(0x0a00_0000 + index as u32));
            attempts.push(limiter.start_attempt(client, now).expect("allowed"));
        }
        let extra = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 1));
        assert_eq!(limiter.start_attempt(extra, now).err(), Some(BUSY_RETRY));
        assert_eq!(limiter.tracked_clients(), MAX_TRACKED_CLIENTS);
    }

    #[test]
    fn trusted_proxies_only_use_forwarded_addresses_from_trusted_peers() {
        let trusted = parse_trusted_proxies("10.0.0.0/8, 192.168.0.0/16").expect("ranges");
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("198.51.100.4, 203.0.113.7, 192.168.1.5"),
        );

        let peer = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2));
        assert_eq!(
            client_ip(peer, &headers, &trusted),
            IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7))
        );
        assert_eq!(
            client_ip(peer, &headers, &[]),
            peer,
            "forwarded addresses require a trusted peer"
        );
        assert_eq!(
            client_ip(IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1)), &headers, &trusted),
            IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1))
        );
    }

    #[test]
    fn forwarded_header_edge_cases_fall_back_safely() {
        let trusted = parse_trusted_proxies("10.0.0.0/8").expect("ranges");
        let peer = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2));
        let mut headers = HeaderMap::new();
        assert_eq!(client_ip(peer, &headers, &trusted), peer);

        headers.insert("x-forwarded-for", HeaderValue::from_static("not-an-ip"));
        assert_eq!(client_ip(peer, &headers, &trusted), peer);

        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("garbage, 203.0.113.7"),
        );
        assert_eq!(
            client_ip(peer, &headers, &trusted),
            IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7))
        );

        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("10.1.1.1, 10.2.2.2"),
        );
        assert_eq!(
            client_ip(peer, &headers, &trusted),
            IpAddr::V4(Ipv4Addr::new(10, 1, 1, 1))
        );
    }

    #[test]
    fn forwarded_addresses_handle_ipv6_and_mapped_peers() {
        let trusted = parse_trusted_proxies("192.0.2.10, 2001:db8::/32").expect("ranges");
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("203.0.113.7, 2001:db8::5"),
        );
        let mapped = "::ffff:192.0.2.10".parse().expect("mapped peer");
        assert_eq!(
            client_ip(mapped, &headers, &trusted),
            IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7))
        );
        let peer = "2001:db8::2".parse().expect("peer");
        assert_eq!(
            client_ip(peer, &headers, &trusted),
            IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7))
        );
    }

    #[test]
    fn trusted_proxy_ranges_validate_input() {
        assert!(parse_trusted_proxies("").expect("empty").is_empty());
        let all = parse_trusted_proxies("0.0.0.0/0, ::/0").expect("all ranges");
        assert!(all[0].contains(IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8))));
        assert!(all[1].contains("2001:db8::1".parse().expect("IPv6")));
        assert!(parse_trusted_proxies("not-an-ip").is_err());
        assert!(parse_trusted_proxies("10.0.0.0/33").is_err());
        assert!(parse_trusted_proxies("2001:db8::/129").is_err());
        assert!(parse_trusted_proxies("10.0.0.0/abc").is_err());
    }

    #[test]
    fn too_many_attempts_response_rounds_retry_after_up() {
        let response = too_many_attempts(Duration::from_millis(1500));
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(response.headers()[header::RETRY_AFTER], "2");
        let response = too_many_attempts(Duration::ZERO);
        assert_eq!(response.headers()[header::RETRY_AFTER], "1");
    }
}
