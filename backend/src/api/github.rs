use super::*;
use crate::{
    Error, auth,
    delivery::transport,
    store::{GithubBinding, LoginMethods},
};
use axum::{
    http::{HeaderMap, header},
    response::{IntoResponse, Redirect, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::Url;
use ring::digest::{SHA256, digest};
use serde_json::json;
use std::{collections::VecDeque, time::Instant};
use tokio::sync::Mutex;

pub const CALLBACK: &str = "/api/auth/github/callback";
const LIFETIME: u64 = 600;
const EXPIRED: &str = "/?github=expired#settings";

pub struct Github {
    flows: Mutex<Flows>,
    token_url: Url,
    user_url: Url,
    local: bool,
}

impl Default for Github {
    fn default() -> Self {
        Self {
            flows: Mutex::default(),
            token_url: Url::parse("https://github.com/login/oauth/access_token").unwrap(),
            user_url: Url::parse("https://api.github.com/user").unwrap(),
            local: false,
        }
    }
}

#[derive(Default)]
struct Flows {
    pending: VecDeque<Flow>,
    revision: u64,
}

struct Flow {
    state: String,
    challenge: String,
    created: Instant,
    credentials: Credentials,
    purpose: Purpose,
}

enum Purpose {
    Bind { session: String },
    Login { user_id: i64 },
}

#[derive(Deserialize)]
pub struct Credentials {
    origin: String,
    client_id: String,
    client_secret: String,
}

#[derive(Deserialize)]
pub struct Login {
    origin: String,
}

#[derive(Deserialize)]
pub struct Callback {
    state: Option<String>,
    code: Option<String>,
    error: Option<String>,
}

pub async fn status(State(app): State<Shared>, headers: HeaderMap) -> Result<Json<LoginMethods>> {
    Ok(Json(
        app.db
            .login_methods(auth::verify(&app, &headers).is_ok())
            .await?,
    ))
}

#[derive(Deserialize)]
pub struct TokenLogin {
    token_login: bool,
}

pub async fn configure(
    State(app): State<Shared>,
    Json(input): Json<TokenLogin>,
) -> Result<StatusCode> {
    app.db.set_token_login(input.token_login).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn valid_origin(origin: &str) -> bool {
    let Ok(url) = Url::parse(origin) else {
        return false;
    };
    origin.len() <= 512
        && url.origin().ascii_serialization() == origin
        && (url.scheme() == "https"
            || (url.scheme() == "http"
                && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))))
}

pub async fn bind(
    State(app): State<Shared>,
    headers: HeaderMap,
    SensitiveJson(client): SensitiveJson<Credentials>,
) -> Result<Response> {
    if !valid_origin(&client.origin) {
        return Err(invalid("请从 HTTPS 或本机回环地址打开控制台后绑定"));
    }
    if [&client.client_id, &client.client_secret]
        .iter()
        .any(|s| s.is_empty() || s.len() > 256 || !s.bytes().all(|b| b.is_ascii_graphic()))
    {
        return Err(invalid("请检查 Client ID 和 Client Secret"));
    }
    let mut flows = app.github.flows.lock().await;
    if app.db.login_methods(false).await?.github {
        return Err(Error(StatusCode::CONFLICT, "请先解除现有 GitHub 绑定"));
    }
    let session = auth::session_id(&headers)?.to_owned();
    flows.start(client, Purpose::Bind { session })
}

pub async fn login(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(input): Json<Login>,
) -> Result<Response> {
    if headers.get("x-gateway-client").is_none_or(|h| h != "web") {
        return Err(invalid("请从控制台发起登录"));
    }
    let mut flows = app.github.flows.lock().await;
    let b = app
        .db
        .github()
        .await?
        .ok_or(invalid("尚未绑定 GitHub 账号"))?;
    if input.origin != b.origin {
        return Err(invalid("请使用绑定 GitHub 时的控制台地址登录"));
    }
    let client = Credentials {
        origin: b.origin,
        client_id: b.client_id,
        client_secret: b.client_secret,
    };
    flows.start(client, Purpose::Login { user_id: b.user_id })
}

pub async fn unbind(State(app): State<Shared>) -> Result<StatusCode> {
    let mut flows = app.github.flows.lock().await;
    flows.invalidate();
    app.auth.revoke_github();
    app.db.unbind_github().await?;
    Ok(StatusCode::NO_CONTENT)
}

fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(digest(&SHA256, verifier.as_bytes()))
}

// Only the short-lived verifier cookie must accompany GitHub's cross-site redirect.
// The regular console session stays SameSite=Strict.
fn verifier_cookie(origin: &str, verifier: &str, ttl: u64) -> String {
    let secure = if origin.starts_with("https://") {
        "; Secure"
    } else {
        ""
    };
    format!("gateway_gh={verifier}; Path={CALLBACK}; HttpOnly; SameSite=Lax; Max-Age={ttl}{secure}")
}

impl Flows {
    fn invalidate(&mut self) {
        self.pending.clear();
        self.revision += 1;
    }

    fn start(&mut self, credentials: Credentials, purpose: Purpose) -> Result<Response> {
        let verifier = auth::random_key()?;
        let flow = Flow {
            state: auth::random_key()?,
            challenge: challenge(&verifier),
            created: Instant::now(),
            credentials,
            purpose,
        };
        let client = &flow.credentials;
        let mut url = Url::parse("https://github.com/login/oauth/authorize").unwrap();
        url.query_pairs_mut()
            .append_pair("client_id", &client.client_id)
            .append_pair("redirect_uri", &format!("{}{CALLBACK}", client.origin))
            .append_pair("state", &flow.state)
            .append_pair("code_challenge", &flow.challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("prompt", "select_account")
            .append_pair("allow_signup", "false");
        let cookie = verifier_cookie(&client.origin, &verifier, LIFETIME);
        self.pending
            .retain(|p| p.created.elapsed().as_secs() < LIFETIME);
        if self.pending.len() >= 64 {
            self.pending.pop_front();
        }
        self.pending.push_back(flow);
        Ok((
            [(header::SET_COOKIE, cookie)],
            Json(json!({"url":url.as_str()})),
        )
            .into_response())
    }

    fn take(&mut self, state: &str, verifier: &str) -> Option<Flow> {
        let challenge = challenge(verifier);
        let index = self
            .pending
            .iter()
            .position(|p| p.state == state && p.challenge == challenge)?;
        self.pending
            .remove(index)
            .filter(|p| p.created.elapsed().as_secs() < LIFETIME)
    }
}

#[derive(Deserialize)]
struct User {
    id: i64,
    login: String,
}

impl Github {
    #[cfg(test)]
    pub fn loopback(address: std::net::SocketAddr) -> Self {
        assert!(address.ip().is_loopback());
        Self {
            token_url: format!("http://{address}/token").parse().unwrap(),
            user_url: format!("http://{address}/user").parse().unwrap(),
            local: true,
            ..Self::default()
        }
    }

    async fn identify(&self, client: &Credentials, code: &str, verifier: &str) -> Option<User> {
        let agent = concat!("Gateway/", env!("GATEWAY_VERSION"));
        let token = transport::client(&self.token_url, self.local)
            .await
            .ok()?
            .post(self.token_url.clone())
            .header(header::USER_AGENT, agent)
            .header(header::ACCEPT, "application/json")
            .form(&[
                ("client_id", client.client_id.as_str()),
                ("client_secret", client.client_secret.as_str()),
                ("redirect_uri", &format!("{}{CALLBACK}", client.origin)),
                ("code", code),
                ("code_verifier", verifier),
            ]);
        let result = transport::read(token, true).await.ok()?;
        let access_token = result["access_token"].as_str().filter(|s| !s.is_empty())?;
        let request = transport::client(&self.user_url, self.local)
            .await
            .ok()?
            .get(self.user_url.clone())
            .header(header::USER_AGENT, agent)
            .header(header::ACCEPT, "application/vnd.github+json")
            .bearer_auth(access_token);
        let user: User = serde_json::from_value(transport::read(request, true).await.ok()?).ok()?;
        (user.id > 0 && !user.login.is_empty()).then_some(user)
    }
}

pub async fn callback(
    State(app): State<Shared>,
    headers: HeaderMap,
    Query(query): Query<Callback>,
) -> Response {
    let Some(verifier) = auth::cookie(&headers, "gateway_gh=") else {
        return Redirect::to(EXPIRED).into_response();
    };
    let (flow, revision) = {
        let mut flows = app.github.flows.lock().await;
        let Some(flow) = flows.take(query.state.as_deref().unwrap_or_default(), verifier) else {
            return Redirect::to(EXPIRED).into_response();
        };
        (flow, flows.revision)
    };
    let clear = verifier_cookie(&flow.credentials.origin, "", 0);
    let Ok(clear) = clear.parse() else {
        return crate::internal("无法清除 GitHub 登录凭证").into_response();
    };
    let mut response = finish(&app, flow, revision, query, verifier).await;
    response.headers_mut().append(header::SET_COOKIE, clear);
    response
}

async fn finish(
    app: &Shared,
    flow: Flow,
    revision: u64,
    query: Callback,
    verifier: &str,
) -> Response {
    let binding = matches!(flow.purpose, Purpose::Bind { .. });
    let fail = |reason: &str| {
        let page = if binding { "#settings" } else { "" };
        Redirect::to(&format!("/?github={reason}{page}")).into_response()
    };
    if query.error.as_deref() == Some("access_denied") {
        return fail("cancelled");
    }
    let Some(code) = query
        .code
        .filter(|s| !s.is_empty() && query.error.is_none())
    else {
        return fail("failed");
    };
    let client = flow.credentials;
    let Some(user) = app.github.identify(&client, &code, verifier).await else {
        return fail("failed");
    };

    // A concurrent unlink must also invalidate callbacks already exchanging a code.
    let mut flows = app.github.flows.lock().await;
    if revision != flows.revision {
        return fail("expired");
    }
    match flow.purpose {
        Purpose::Bind { session } => {
            if !app.auth.valid(&session) {
                return fail("expired");
            }
            let binding = GithubBinding {
                origin: client.origin,
                client_id: client.client_id,
                client_secret: client.client_secret,
                user_id: user.id,
                login: user.login,
            };
            if app.db.bind_github(binding).await.is_err() {
                return fail("failed");
            }
            flows.invalidate();
            Redirect::to("/#settings").into_response()
        }
        Purpose::Login { user_id } => {
            if user.id != user_id {
                return fail("denied");
            }
            let secure = client.origin.starts_with("https://");
            let Ok(cookie) = app.auth.issue(auth::Login::Github, secure) else {
                return fail("failed");
            };
            ([(header::SET_COOKIE, cookie)], Redirect::to("/")).into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_retained_browser_cookie_cannot_extend_the_authorization_deadline() {
        let mut flows = Flows::default();
        flows.pending.push_back(Flow {
            state: "state".into(),
            challenge: challenge("verifier"),
            created: Instant::now() - std::time::Duration::from_secs(LIFETIME),
            credentials: Credentials {
                origin: "http://127.0.0.1:3000".into(),
                client_id: "client".into(),
                client_secret: "test-secret".into(),
            },
            purpose: Purpose::Login { user_id: 42 },
        });
        assert!(flows.take("state", "verifier").is_none());
        assert!(flows.pending.is_empty());
    }
}
