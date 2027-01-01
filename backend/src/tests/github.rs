use super::*;

#[tokio::test]
async fn github_binding_is_persistent_and_cannot_be_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("push.db");
    let db = store::Db::open(path.clone()).await.unwrap();
    let binding = |user_id| store::GithubBinding {
        origin: "https://push.example.com".into(),
        client_id: "client".into(),
        client_secret: "secret".into(),
        user_id,
        login: "octocat".into(),
    };
    assert!(db.github().await.unwrap().is_none());
    db.bind_github(binding(42)).await.unwrap();
    db.set_token_login(false).await.unwrap();
    drop(db);
    let db = store::Db::open(path).await.unwrap();
    assert!(!db.login_methods(false).await.unwrap().token_login);
    assert_eq!(db.bind_github(binding(43)).await.unwrap_err().0, 409);
    let saved = db.github().await.unwrap().unwrap();
    assert_eq!(saved.user_id, 42);
    assert_eq!(saved.client_secret, "secret");
    db.unbind_github().await.unwrap();
    assert!(db.github().await.unwrap().is_none());
    assert!(db.login_methods(false).await.unwrap().token_login);
}

#[test]
fn github_revocation_keeps_token_sessions() {
    let auth = auth::Auth::new(ADMIN.into()).unwrap();
    let issue = |login| {
        let cookie = auth.issue(login, true).unwrap();
        assert!(cookie.contains("; Secure"));
        cookie
            .split(';')
            .next()
            .unwrap()
            .strip_prefix("push_sid=")
            .unwrap()
            .to_owned()
    };
    let token = issue(auth::Login::Token);
    let github = issue(auth::Login::Github);
    assert!(auth.valid(&github));
    auth.revoke_github();
    assert!(!auth.valid(&github));
    assert!(auth.valid(&token));
}

const STATUS: &str = "/api/auth/github";
const SETTINGS: &str = "/api/settings/github";
const ORIGIN: &str = "https://push.example.com";

async fn provider() -> (Site, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let gh = api::github::Github::loopback(listener.local_addr().unwrap());
    let service = Router::new()
        .route(
            "/token",
            post(|headers: axum::http::HeaderMap, body: String| async move {
                assert_eq!(headers[header::ACCEPT], "application/json");
                let form: std::collections::HashMap<String, String> =
                    serde_urlencoded::from_str(&body).unwrap();
                assert_eq!(form["client_id"], "client");
                assert_eq!(form["client_secret"], "test-secret");
                assert_eq!(
                    form["redirect_uri"],
                    format!("{ORIGIN}{}", api::github::CALLBACK)
                );
                assert_eq!(form["code_verifier"].len(), 64);
                match form["code"].as_str() {
                    "invalid" => Json(json!({"error":"bad_verification_code"})),
                    code => Json(json!({"access_token":format!("access-{code}")})),
                }
            }),
        )
        .route(
            "/user",
            get(|headers: axum::http::HeaderMap| async move {
                assert!(headers.contains_key(header::USER_AGENT));
                let (id, login) = match headers[header::AUTHORIZATION].to_str().unwrap() {
                    "Bearer access-owner" => (42, "octocat"),
                    "Bearer access-renamed" => (42, "new-name"),
                    "Bearer access-stranger" => (99, "octocat"),
                    _ => panic!("unexpected access token"),
                };
                Json(json!({"id":id,"login":login}))
            }),
        );
    let server = tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
    (Site::with_github(false, gh).await, server)
}

async fn begin(site: &Site, bind: bool) -> (String, String) {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let (path, data) = if bind {
        (
            SETTINGS,
            json!({"origin":ORIGIN, "client_id":"client", "client_secret":"test-secret"}),
        )
    } else {
        (STATUS, json!({"origin":ORIGIN}))
    };
    let request = Request::builder()
        .method("POST")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-push-client", "web")
        .header(header::COOKIE, if bind { site.cookie.as_str() } else { "" })
        .body(Body::from(data.to_string()))
        .unwrap();
    let res = site.router.clone().oneshot(request).await.unwrap();
    assert_eq!(res.status(), 200);
    let cookie = res.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(
        cookie.contains("SameSite=Lax") && cookie.contains("HttpOnly") && cookie.contains("Secure")
    );
    let cookie = cookie.split(';').next().unwrap().to_owned();
    let verifier = cookie.strip_prefix("push_gh=").unwrap();
    let body: Value =
        serde_json::from_slice(&to_bytes(res.into_body(), 4096).await.unwrap()).unwrap();
    let url = reqwest::Url::parse(body["url"].as_str().unwrap()).unwrap();
    assert_eq!(url.origin().ascii_serialization(), "https://github.com");
    assert_eq!(url.path(), "/login/oauth/authorize");
    assert!(!url.as_str().contains("test-secret") && !url.as_str().contains(verifier));
    let query: std::collections::HashMap<_, _> = url.query_pairs().collect();
    assert_eq!(
        query["redirect_uri"],
        format!("{ORIGIN}{}", api::github::CALLBACK)
    );
    assert!(!query.contains_key("scope"));
    assert_eq!(query["code_challenge_method"], "S256");
    assert_eq!(
        query["code_challenge"],
        URL_SAFE_NO_PAD.encode(ring::digest::digest(
            &ring::digest::SHA256,
            verifier.as_bytes()
        ))
    );
    (query["state"].to_string(), cookie)
}

async fn callback(
    site: &Site,
    state: &str,
    cookie: &str,
    query: &str,
    expected: &str,
) -> Option<String> {
    let request = Request::builder()
        .uri(format!("{}?state={state}&{query}", api::github::CALLBACK))
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    let res = site.router.clone().oneshot(request).await.unwrap();
    assert_eq!(res.status(), 303);
    assert_eq!(res.headers()[header::LOCATION], expected);
    let sid = res
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap())
        .find(|v| v.starts_with("push_sid="));
    assert_eq!(sid.is_some(), expected == "/");
    sid.map(|v| {
        assert!(v.contains("HttpOnly") && v.contains("SameSite=Strict") && v.contains("Secure"));
        v.split(';').next().unwrap().to_owned()
    })
}

#[tokio::test]
async fn only_the_bound_github_id_can_login_and_unbinding_restores_token_login() {
    let (mut site, server) = provider().await;
    let disabled = json!({"token_login":false});
    site.call("PUT", SETTINGS, disabled.clone(), 400).await;
    site.call("POST", STATUS, json!({"origin":ORIGIN}), 400)
        .await;
    let (state, cookie) = begin(&site, true).await;
    callback(&site, &state, &cookie, "code=owner", "/#settings").await;
    let settings = site.call("GET", STATUS, Value::Null, 200).await;
    assert_eq!(
        settings,
        json!({"github":true, "login":"octocat", "user_id":"42", "origin":ORIGIN, "token_login":true})
    );
    site.call(
        "POST",
        STATUS,
        json!({"origin":"https://other.example.com"}),
        400,
    )
    .await;
    site.call("PUT", SETTINGS, disabled.clone(), 204).await;
    assert_eq!(
        site.request("POST", "/api/session", ADMIN, "", "")
            .await
            .status(),
        403
    );
    site.call("PUT", SETTINGS, json!({"token_login":true}), 204)
        .await;
    assert_eq!(
        site.request("POST", "/api/session", ADMIN, "", "")
            .await
            .status(),
        200
    );
    site.call("PUT", SETTINGS, disabled, 204).await;
    let public = site.request("GET", STATUS, "", "", "").await;
    let public: Value =
        serde_json::from_slice(&to_bytes(public.into_body(), 1024).await.unwrap()).unwrap();
    assert_eq!(public, json!({"github":true,"token_login":false}));

    let (state, cookie) = begin(&site, false).await;
    callback(&site, &state, &cookie, "code=stranger", "/?github=denied").await;
    let (state, cookie) = begin(&site, false).await;
    site.cookie = callback(&site, &state, &cookie, "code=renamed", "/")
        .await
        .unwrap();
    site.call("GET", "/api/channels", Value::Null, 200).await;
    let (state, cookie) = begin(&site, false).await;
    site.call("DELETE", SETTINGS, Value::Null, 204).await;
    callback(
        &site,
        &state,
        &cookie,
        "code=owner",
        "/?github=expired#settings",
    )
    .await;
    site.call("GET", "/api/channels", Value::Null, 401).await;
    assert_eq!(
        site.request("POST", "/api/session", ADMIN, "", "")
            .await
            .status(),
        200
    );
    server.abort();
}

#[tokio::test]
async fn github_binding_requires_a_live_admin_session_and_single_use_browser_state() {
    let (site, server) = provider().await;
    for method in ["POST", "PUT", "DELETE"] {
        assert_eq!(
            site.request(method, SETTINGS, "cookie", "application/json", "{}")
                .await
                .status(),
            401
        );
    }
    for origin in [
        "http://example.com",
        "https://a.example/evil",
        "https://foo@a.example",
        "null",
    ] {
        site.call(
            "POST",
            SETTINGS,
            json!({"origin":origin,"client_id":"client","client_secret":"secret"}),
            400,
        )
        .await;
    }
    let (state, cookie) = begin(&site, true).await;
    let expired = "/?github=expired#settings";
    callback(&site, "wrong", &cookie, "code=owner", expired).await;
    callback(&site, &state, "push_gh=wrong", "code=owner", expired).await;
    callback(&site, &state, "", "code=owner", expired).await;
    callback(
        &site,
        &state,
        &cookie,
        "error=access_denied",
        "/?github=cancelled#settings",
    )
    .await;
    callback(&site, &state, &cookie, "code=owner", expired).await;
    let (state, cookie) = begin(&site, true).await;
    callback(
        &site,
        &state,
        &cookie,
        "code=invalid",
        "/?github=failed#settings",
    )
    .await;
    let (state, cookie) = begin(&site, true).await;
    site.call("DELETE", "/api/session", Value::Null, 204).await;
    callback(&site, &state, &cookie, "code=owner", expired).await;
    assert_eq!(
        site.call("GET", STATUS, Value::Null, 200).await,
        json!({"github":false,"token_login":true})
    );
    server.abort();
}
