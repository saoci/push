use crate::{
    App, Error, Result, Shared, internal,
    store::{hooks, tokens},
};
use axum::{
    extract::{Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::Next,
    response::Response,
};
use std::{
    collections::VecDeque,
    sync::{Mutex, MutexGuard},
    time::Instant,
};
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
        println!("Administrator token saved to DATA_DIR/admin.token");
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

    fn sessions(&self) -> MutexGuard<'_, VecDeque<Session>> {
        self.sessions.lock().unwrap_or_else(|poisoned| {
            // After an interrupted mutation, require every client to log in again.
            let mut sessions = poisoned.into_inner();
            sessions.clear();
            self.sessions.clear_poison();
            sessions
        })
    }

    pub fn valid(&self, id: &str) -> bool {
        self.sessions().iter().any(|s| {
            bool::from(s.id.as_bytes().ct_eq(id.as_bytes())) && s.created.elapsed().as_secs() < TTL
        })
    }

    pub fn issue(&self, login: Login, secure: bool) -> Result<String> {
        let id = random_key()?;
        let secure = if secure { "; Secure" } else { "" };
        let cookie = format!(
            "gateway_sid={id}; Path=/api; SameSite=Strict; HttpOnly; Max-Age={TTL}{secure}"
        );
        let mut sessions = self.sessions();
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

    pub fn login(&self, headers: &HeaderMap, secure: bool) -> Result<String> {
        let token = credential(headers).ok_or(DENIED)?;
        if !bool::from(token.as_bytes().ct_eq(self.admin.as_bytes())) {
            return Err(DENIED);
        }
        self.issue(Login::Token, secure)
    }

    pub fn revoke(&self, id: &str) {
        self.sessions().retain(|s| s.id != id);
    }

    pub fn revoke_github(&self) {
        self.sessions().retain(|s| s.login != Login::Github);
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
    if headers.get("x-gateway-client").is_none_or(|h| h != "web") {
        return Err(DENIED);
    }
    cookie(headers, "gateway_sid=").ok_or(DENIED)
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

// Scope is checked inside the same transaction as fan-out and record creation.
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

    pub async fn grant(
        &self,
        db: &tokio_postgres::Transaction<'_>,
        action: Action,
        limits: &crate::runtime::Limiter<(String, bool)>,
        rpm: u32,
    ) -> Result<Grant> {
        let mut can_status = true;
        let legacy_status = action == Action::Status && self.issuer().is_none();
        let mut quota = if legacy_status { 300 } else { rpm };
        let channel_id = match self {
            Self::All => None,
            Self::Named(hash) => {
                let token = tokens::active(db, hash).await?;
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
                token.channel_id
            }
            Self::Global(hash) => {
                tokens::verify_push_token(db, hash).await?;
                None
            }
            Self::Fixed(id) => Some(*id),
            Self::Hook { hash, revision } => hooks::active_channel(db, hash, *revision).await?,
            Self::Channel(hash) => Some(tokens::channel_for_token(db, hash).await?),
        };
        if !matches!(self, Self::All | Self::Fixed(_)) {
            limits.check((self.namespace(), legacy_status), quota)?;
        }
        if let Self::Named(hash) = self {
            tokens::mark_used(db, hash).await?;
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
