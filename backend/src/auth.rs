use crate::{App, Error, Result, Shared, internal};
use axum::{
    Json,
    extract::{Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::{collections::VecDeque, sync::Mutex, time::Instant};
use subtle::ConstantTimeEq;

pub const DENIED: Error = Error(StatusCode::UNAUTHORIZED, "令牌无效或会话已过期");
const TTL: u64 = 12 * 60 * 60;

pub struct Auth {
    admin: String,
    push: String,
    sessions: Mutex<VecDeque<(String, Instant)>>,
}

impl Auth {
    pub fn new(admin: String, push: String) -> std::result::Result<Self, &'static str> {
        if admin == push
            || [&admin, &push].iter().any(|key| {
                key.len() < 24 || key.len() > 256 || !key.bytes().all(|c| c.is_ascii_graphic())
            })
        {
            return Err(
                "ADMIN_TOKEN and PUSH_TOKEN must be distinct, 24–256 printable ASCII characters without spaces",
            );
        }
        Ok(Self {
            admin,
            push,
            sessions: Mutex::default(),
        })
    }
}

pub fn random_key() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| internal("随机数生成失败"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn digest(key: &str) -> String {
    ring::digest::digest(&ring::digest::SHA256, key.as_bytes())
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn bearer(headers: &HeaderMap, expected: &str) -> Result<()> {
    let value = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or(DENIED)?;
    if value.as_bytes().ct_eq(expected.as_bytes()).into() {
        Ok(())
    } else {
        Err(DENIED)
    }
}

fn session_id(headers: &HeaderMap) -> Result<&str> {
    // A custom header also keeps cross-origin forms from using the session.
    if headers.get("x-push-client").is_none_or(|h| h != "web") {
        return Err(DENIED);
    }
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(';'))
        .find_map(|v| v.trim().strip_prefix("push_sid="))
        .ok_or(DENIED)
}

pub fn verify(app: &App, headers: &HeaderMap) -> Result<()> {
    let id = session_id(headers)?;
    let valid = app
        .auth
        .sessions
        .lock()
        .unwrap()
        .iter()
        .any(|(token, time)| {
            token.as_bytes().ct_eq(id.as_bytes()).into() && time.elapsed().as_secs() < TTL
        });
    if !valid {
        return Err(DENIED);
    }
    Ok(())
}

pub async fn admin(State(app): State<Shared>, req: Request, next: Next) -> Result<Response> {
    verify(&app, req.headers())?;
    Ok(next.run(req).await)
}

pub async fn login(State(app): State<Shared>, headers: HeaderMap) -> Result<Response> {
    bearer(&headers, &app.auth.admin)?;
    let id = random_key()?;
    let cookie = format!("push_sid={id}; Path=/api; SameSite=Strict; HttpOnly; Max-Age={TTL}");
    let mut sessions = app.auth.sessions.lock().unwrap();
    if sessions.len() >= 16 {
        sessions.pop_front();
    }
    sessions.push_back((id, Instant::now()));
    Ok(([(header::SET_COOKIE, cookie)], session_info()).into_response())
}

pub async fn logout(State(app): State<Shared>, headers: HeaderMap) -> Result<Response> {
    let id = session_id(&headers)?;
    app.auth
        .sessions
        .lock()
        .unwrap()
        .retain(|(token, _)| token != id);
    Ok((
        [(
            header::SET_COOKIE,
            "push_sid=; Path=/api; SameSite=Strict; HttpOnly; Max-Age=0",
        )],
        StatusCode::NO_CONTENT,
    )
        .into_response())
}

fn session_info() -> Json<Value> {
    Json(json!({"version":env!("CARGO_PKG_VERSION")}))
}

pub async fn session(State(app): State<Shared>, headers: HeaderMap) -> Response {
    if verify(&app, &headers).is_ok() {
        session_info().into_response()
    } else {
        StatusCode::NO_CONTENT.into_response()
    }
}

// Scope is checked inside the same SQLite transaction as fan-out and record creation.
pub enum Scope {
    All,
    Channel(String),
    Fixed(i64),
}

impl Scope {
    pub fn channel(&self, db: &tokio_rusqlite::rusqlite::Connection) -> Result<Option<i64>> {
        use tokio_rusqlite::OptionalExtension;
        match self {
            Self::All => Ok(None),
            Self::Fixed(id) => Ok(Some(*id)),
            Self::Channel(hash) => db
                .query_row(
                    "SELECT id FROM channels WHERE token_hash=? AND enabled=1",
                    [hash],
                    |r| r.get(0),
                )
                .optional()?
                .map(Some)
                .ok_or(DENIED),
        }
    }
}

pub fn credential(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

pub fn authorize(app: &App, key: &str) -> Result<Scope> {
    if bool::from(key.as_bytes().ct_eq(app.auth.push.as_bytes())) {
        return Ok(Scope::All);
    }
    if key.len() != 64 || !key.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(DENIED);
    }
    Ok(Scope::Channel(digest(key)))
}
