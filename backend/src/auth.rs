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
    sessions: Mutex<VecDeque<Session>>,
}

#[derive(PartialEq)]
pub enum Login {
    Token,
    Github,
}

struct Session {
    id: String,
    created: Instant,
    login: Login,
}

impl Auth {
    pub fn load(dir: &std::path::Path) -> std::result::Result<Self, Box<dyn std::error::Error>> {
        use std::{fs, io::Write};
        let path = dir.join("admin.token");
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() => {
                let key = fs::read_to_string(path)?;
                return Ok(Self::new(key)?);
            }
            Ok(_) => return Err("Expected a regular file at DATA_DIR/admin.token".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let auth = Self::new(random_key().map_err(|e| e.1)?)?;
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(path)?;
        file.write_all(auth.admin.as_bytes())?;
        file.sync_all()?;
        println!("ADMIN_TOKEN={}", auth.admin);
        Ok(auth)
    }

    pub fn new(admin: String) -> std::result::Result<Self, &'static str> {
        if !hex_key(&admin) {
            return Err("Invalid saved admin.token");
        }
        Ok(Self {
            admin,
            sessions: Mutex::default(),
        })
    }

    pub fn valid(&self, id: &str) -> bool {
        self.sessions.lock().unwrap().iter().any(|s| {
            bool::from(s.id.as_bytes().ct_eq(id.as_bytes())) && s.created.elapsed().as_secs() < TTL
        })
    }

    pub fn issue(&self, login: Login, secure: bool) -> Result<String> {
        let id = random_key()?;
        let secure = if secure { "; Secure" } else { "" };
        let cookie =
            format!("push_sid={id}; Path=/api; SameSite=Strict; HttpOnly; Max-Age={TTL}{secure}");
        let mut sessions = self.sessions.lock().unwrap();
        if sessions.len() >= 16 {
            sessions.pop_front();
        }
        sessions.push_back(Session {
            id,
            created: Instant::now(),
            login,
        });
        Ok(cookie)
    }

    pub fn revoke_github(&self) {
        self.sessions
            .lock()
            .unwrap()
            .retain(|s| s.login != Login::Github);
    }
}

fn hex_key(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn push_key(key: &str) -> bool {
    key.strip_prefix("push_").is_some_and(hex_key)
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

pub fn cookie<'a>(headers: &'a HeaderMap, prefix: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(';'))
        .find_map(|v| v.trim().strip_prefix(prefix))
}

pub fn session_id(headers: &HeaderMap) -> Result<&str> {
    // A custom header also keeps cross-origin forms from using the session.
    if headers.get("x-push-client").is_none_or(|h| h != "web") {
        return Err(DENIED);
    }
    cookie(headers, "push_sid=").ok_or(DENIED)
}

pub fn verify(app: &App, headers: &HeaderMap) -> Result<()> {
    if !app.auth.valid(session_id(headers)?) {
        return Err(DENIED);
    }
    Ok(())
}

pub async fn admin(State(app): State<Shared>, req: Request, next: Next) -> Result<Response> {
    verify(&app, req.headers())?;
    Ok(next.run(req).await)
}

pub async fn login(State(app): State<Shared>, headers: HeaderMap) -> Result<Response> {
    if !app.db.login_methods(false).await?.token_login {
        return Err(Error(
            StatusCode::FORBIDDEN,
            "密码登录已关闭，请使用 GitHub 登录",
        ));
    }
    bearer(&headers, &app.auth.admin)?;
    let secure = headers
        .get(header::ORIGIN)
        .is_some_and(|v| v.as_bytes().starts_with(b"https://"));
    let cookie = app.auth.issue(Login::Token, secure)?;
    Ok(([(header::SET_COOKIE, cookie)], session_info()).into_response())
}

pub async fn logout(State(app): State<Shared>, headers: HeaderMap) -> Result<Response> {
    let id = session_id(&headers)?;
    app.auth.sessions.lock().unwrap().retain(|s| s.id != id);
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
    Global(String),
    Channel(String),
    Named(String),
    Fixed(i64),
    Hook { hash: String, revision: i64 },
}

#[derive(PartialEq, Eq, Clone, Copy)]
pub enum Action {
    Send,
    Status,
    Retry,
}

pub struct Grant {
    pub channel_id: Option<i64>,
    pub can_status: bool,
    pub private: bool,
}

impl Scope {
    pub fn issuer(&self) -> Option<&str> {
        match self {
            Self::Named(hash) => Some(hash),
            _ => None,
        }
    }

    // Idempotency keys are scoped to a credential, never to a mutable route.
    pub fn namespace(&self) -> String {
        match self {
            Self::All => "admin".into(),
            Self::Fixed(id) => format!("test:{id}"),
            Self::Global(hash) => format!("global:{hash}"),
            Self::Channel(hash) => format!("channel:{hash}"),
            Self::Named(hash) => format!("named:{hash}"),
            Self::Hook { hash, .. } => format!("hook:{hash}"),
        }
    }

    pub fn grant(
        &self,
        db: &tokio_rusqlite::rusqlite::Connection,
        action: Action,
        limits: &crate::runtime::Limiter<(String, bool)>,
        rpm: u32,
    ) -> Result<Grant> {
        use tokio_rusqlite::OptionalExtension;
        let mut can_status = true;
        let legacy_status = action == Action::Status && self.issuer().is_none();
        let mut quota = if legacy_status { 300 } else { rpm };
        let channel_id = match self {
            Self::All => Ok(None),
            Self::Named(hash) => {
                let token = crate::store::tokens::active(db, hash)?;
                let allowed = match action {
                    Action::Send => token.can_send,
                    Action::Status => token.can_status,
                    Action::Retry => token.can_retry,
                };
                if !allowed {
                    return Err(Error(StatusCode::FORBIDDEN, "令牌无此权限"));
                }
                can_status = token.can_status;
                quota = token.rpm;
                Ok(token.channel_id)
            }
            Self::Global(hash) => db
                .query_row("SELECT 1 FROM push_token WHERE hash=?", [hash], |_| {
                    Ok(None)
                })
                .optional()?
                .ok_or(DENIED),
            Self::Fixed(id) => Ok(Some(*id)),
            Self::Hook { hash, revision } => db
                .query_row(
                    "SELECT channel_id FROM hooks WHERE key_hash=? AND enabled=1 AND revision=?",
                    (hash, revision),
                    |r| r.get(0),
                )
                .optional()?
                .ok_or(Error(StatusCode::NOT_FOUND, "Webhook 不存在或已变更")),
            Self::Channel(hash) => db
                .query_row(
                    "SELECT id FROM channels WHERE token_hash=? AND enabled=1",
                    [hash],
                    |r| r.get(0),
                )
                .optional()?
                .map(Some)
                .ok_or(DENIED),
        }?;
        if !matches!(self, Self::All | Self::Fixed(_)) {
            limits.check((self.namespace(), legacy_status), quota)?;
        }
        if let Self::Named(hash) = self {
            db.execute("UPDATE named_tokens SET last_used_at=unixepoch() WHERE hash=? AND last_used_at IS NOT unixepoch()", [hash])?;
        }
        Ok(Grant {
            channel_id,
            can_status,
            private: channel_id.is_some() && matches!(self, Self::Channel(_) | Self::Named(_)),
        })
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
    if bool::from(key.as_bytes().ct_eq(app.auth.admin.as_bytes())) {
        return Err(DENIED);
    }
    if push_key(key) {
        Ok(Scope::Global(digest(key)))
    } else if key.strip_prefix("key_").is_some_and(hex_key) {
        Ok(Scope::Named(digest(key)))
    } else if hex_key(key) {
        Ok(Scope::Channel(digest(key)))
    } else {
        Err(DENIED)
    }
}
