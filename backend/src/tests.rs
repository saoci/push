mod access;
mod backup;
mod channel_ops;
mod dns;
mod github;
mod hooks;
mod monitors;
mod site;
mod status_pages;
use super::*;
use axum::{
    body::{Body, to_bytes},
    http::Method,
};
use serde_json::Value;
use tower::ServiceExt;

const ADMIN: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PUSH: &str = "push_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

struct Site {
    router: Router,
    cookie: String,
    db: store::Db,
    dir: tempfile::TempDir,
}

impl Site {
    async fn new(local_hooks: bool) -> Self {
        Self::with_github(local_hooks, Default::default()).await
    }

    async fn with_github(local_hooks: bool, github: api::github::Github) -> Self {
        Self::with_runtime(local_hooks, github, Default::default()).await
    }

    async fn with_runtime(
        local_hooks: bool,
        github: api::github::Github,
        runtime: runtime::Runtime,
    ) -> Self {
        let db = store::Db::test().await;
        let dir = tempfile::tempdir().unwrap();
        // Test imports must not send fixture domain names to public registries.
        let mut dns = crate::dns::Service::new(dir.path(), local_hooks);
        dns.registry_lookup = dns::registry_dates;
        let app = Arc::new(App {
            db: db.clone(),
            dns,
            auth: auth::Auth::new(ADMIN.into()).unwrap(),
            github,
            local_hooks,
            local_monitors: local_hooks,
            probe_slots: Semaphore::new(16),
            aliases: api::compat::aliases("").unwrap(),
            capacity: Arc::new(Semaphore::new(32)),
            backup_slots: Arc::new(Semaphore::new(2)),
            runtime,
        });
        runtime::start(&app).await.unwrap();
        let router = router(app);
        let mut site = Self {
            router,
            cookie: String::new(),
            db,
            dir,
        };
        let login = site.request("POST", "/api/session", ADMIN, "", "").await;
        assert_eq!(login.status(), 200);
        let cookie = login.headers()[header::SET_COOKIE].to_str().unwrap();
        assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
        site.cookie = cookie.split(';').next().unwrap().into();
        site.call("PUT", "/api/push-token", json!({"token":PUSH}), 204)
            .await;
        site
    }

    async fn request(
        &self,
        method: &str,
        path: &str,
        token: &str,
        mime: &str,
        body: &str,
    ) -> Response {
        let mut req = Request::builder()
            .method(method.parse::<Method>().unwrap())
            .uri(path)
            .header(header::CONTENT_TYPE, mime);
        if token == "session" {
            req = req
                .header(header::COOKIE, &self.cookie)
                .header("x-gateway-client", "web");
        } else if token == "cookie" {
            req = req.header(header::COOKIE, &self.cookie);
        } else if !token.is_empty() {
            req = req.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        self.router
            .clone()
            .oneshot(req.body(Body::from(body.to_owned())).unwrap())
            .await
            .unwrap()
    }
    async fn call(&self, method: &str, path: &str, body: Value, expected: u16) -> Value {
        let key = if path.starts_with("/push") {
            PUSH
        } else {
            "session"
        };
        let resp = self
            .request(method, path, key, "application/json", &body.to_string())
            .await;
        let status = resp.status();
        let text = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(
            status,
            expected,
            "{path}: {}",
            String::from_utf8_lossy(&text)
        );
        if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&text).unwrap()
        }
    }
    async fn list(&self) -> Value {
        self.call("GET", "/api/messages", Value::Null, 200).await
    }
}

#[tokio::test]
async fn credentials_and_logout() {
    assert!(auth::Auth::new(PUSH.into()).is_err());
    assert!(auth::Auth::new("short".into()).is_err());
    let site = Site::new(false).await;
    for key in ["", PUSH, "cookie"] {
        assert_eq!(
            site.request("GET", "/api/channels", key, "", "")
                .await
                .status(),
            401
        );
        assert_eq!(
            site.request("POST", "/api/session", key, "", "")
                .await
                .status(),
            401
        );
    }
    for key in ["", ADMIN, "session"] {
        assert_eq!(
            site.request("POST", "/push", key, "", "").await.status(),
            401
        );
    }
    site.call("DELETE", "/api/session", Value::Null, 204).await;
    site.call("GET", "/api/messages", Value::Null, 401).await;
    assert_eq!(
        site.request("GET", "/healthz", "", "", "").await.status(),
        200
    );
}

#[tokio::test]
async fn input_formats_search_pagination_and_stats() {
    let site = Site::new(false).await;
    site.call("GET", "/push?desp=from%20query", Value::Null, 200)
        .await;
    let form = site
        .request(
            "POST",
            "/push",
            PUSH,
            "application/x-www-form-urlencoded; charset=UTF-8",
            "description=from+form",
        )
        .await;
    assert_eq!(form.status(), 200);
    let msg = site
        .call(
            "POST",
            "/push",
            json!({"title":"部署","content":"第一行\n第二行"}),
            200,
        )
        .await;
    assert_eq!(msg["results"][0]["kind"], "inbox");
    let at = msg["results"][0]["created_at"].as_i64().unwrap();
    let stats = site
        .call(
            "GET",
            &format!("/api/stats?edges={},{}", at - 60, at + 60),
            Value::Null,
            200,
        )
        .await;
    assert_eq!(stats, json!([{"total":3,"success":3,"failed":0}]));
    let page = site
        .call(
            "GET",
            "/api/messages?limit=1&page=2&q=from&status=success",
            Value::Null,
            200,
        )
        .await;
    assert_eq!(page["total"], 2);
    assert_eq!(page["items"][0]["content"], "from query");
    assert_eq!(site.list().await["items"][0]["content"], "第一行\n第二行");
}

#[tokio::test]
async fn named_fanout_preserves_request_order_and_rejects_missing_channels_atomically() {
    let site = Site::new(false).await;
    for name in ["first", "second"] {
        site.call(
            "POST",
            "/api/channels",
            json!({"name":name,"kind":"websocket","secret":format!("private-websocket-key-for-{name}"),"enabled":true}),
            201,
        )
        .await;
    }
    site.call(
        "POST",
        "/push",
        json!({"content":"invalid","channels":["second","missing","first"]}),
        404,
    )
    .await;
    assert_eq!(site.list().await["total"], 0);
    let result = site
        .call(
            "POST",
            "/push",
            json!({"content":"ordered","channels":["second","first","second"],"async":true}),
            202,
        )
        .await;
    let items = result["results"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["channel"], "second");
    assert_eq!(items[1]["channel"], "first");
}

#[tokio::test]
async fn invalid_fanout_is_atomic() {
    let site = Site::new(false).await;
    for body in [
        json!({"content":" "}),
        json!({"content":"x","channels":[]}),
        json!({"content":"x","channel":" "}),
        json!({"content":"x","channel":"a","channels":["a"]}),
        json!({"desp":"x","typo":"a"}),
        json!({"content":"x".repeat(12001)}),
        json!({"content":"x","channels":vec!["a";17]}),
    ] {
        site.call("POST", "/push", body, 400).await;
    }
    let big = site
        .request(
            "POST",
            "/push",
            PUSH,
            "application/json",
            &"x".repeat(65537),
        )
        .await;
    assert_eq!(big.status(), 413);
    let body = json!({"kind":"webhook","name":"z","secret":"https://example.com","enabled":false});
    site.call("POST", "/api/channels", body, 201).await;
    site.call(
        "POST",
        "/push",
        json!({"content":"test","channels":["本地收件箱","z"]}),
        400,
    )
    .await;
    site.call(
        "POST",
        "/push",
        json!({"content":"test","channel":"本地收件箱,unknown"}),
        404,
    )
    .await;
    assert_eq!(site.list().await["total"], 0);
}

#[tokio::test]
async fn channel_protection_and_redaction() {
    let site = Site::new(false).await;
    for url in [
        "http://localhost/s",
        "http://[::1]/s",
        "file:///etc/hosts",
        "http://169.254.169.254/",
        "https://user@example.com/",
    ] {
        site.call(
            "POST",
            "/api/channels",
            json!({"name":"x","kind":"webhook","secret":url,"enabled":true}),
            400,
        )
        .await;
    }
    let input = json!({"name":"tg","kind":"telegram","secret":"123:secret","target":"private","enabled":true});
    site.call("POST", "/api/channels", input.clone(), 201).await;
    site.call("POST", "/api/channels", input.clone(), 409).await;
    let list = site
        .call("GET", "/api/channels", Value::Null, 200)
        .await
        .to_string();
    assert!(!list.contains("secret") && !list.contains("private"));
    site.call("PUT", "/api/channels/2/default", Value::Null, 204)
        .await;
    site.call("DELETE", "/api/channels/2", Value::Null, 400)
        .await;
    site.call("DELETE", "/api/channels/1", Value::Null, 400)
        .await;
    site.call(
        "PUT",
        "/api/channels/2",
        json!({"name":"backup","kind":"telegram","enabled":false}),
        400,
    )
    .await;
    site.call("PUT", "/api/channels/1/default", Value::Null, 204)
        .await;
    site.call("DELETE", "/api/channels/2", Value::Null, 204)
        .await;
}

#[tokio::test]
async fn real_webhook_delivery_and_partial_failures() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::channel(4);
    let hooks = Router::new()
        .route(
            "/ok",
            post(move |Json(body): Json<Value>| async move {
                tx.send(body).await.unwrap();
                StatusCode::NO_CONTENT
            }),
        )
        .route(
            "/unavailable",
            post(|| async { (StatusCode::SERVICE_UNAVAILABLE, "do-not-expose") }),
        )
        .route(
            "/redirect",
            post(|| async { axum::response::Redirect::temporary("/ok") }),
        );
    let server = tokio::spawn(async move { axum::serve(listener, hooks).await.unwrap() });
    let site = Site::new(true).await;
    for name in ["ok", "unavailable", "redirect"] {
        site.call("POST","/api/channels",json!({"name":name,"kind":"webhook","enabled":true,"secret":format!("http://{address}/{name}")}),201).await;
    }
    site.call(
        "PUT",
        "/api/channels/2",
        json!({"name":"renamed","kind":"webhook","enabled":true}),
        200,
    )
    .await;
    site.call("PUT", "/api/channels/2/default", Value::Null, 204)
        .await;
    site.call("POST", "/push", json!({"content":"default"}), 200)
        .await;
    assert_eq!(rx.recv().await.unwrap()["content"], "default");
    let data = json!({"title":"标题","content":"内容","channel":"redirect,renamed,unavailable,renamed,本地收件箱"});
    let report = site.call("POST", "/api/send", data, 502).await;
    assert_eq!(report["success"], false);
    assert_eq!(report["results"].as_array().unwrap().len(), 4);
    assert_eq!(
        rx.recv().await.unwrap(),
        json!({"channel":"renamed","title":"标题","content":"内容"})
    );
    assert!(rx.try_recv().is_err());
    let failures = site
        .call("GET", "/api/messages?status=failed", Value::Null, 200)
        .await;
    assert_eq!(failures["total"], 2);
    assert!(!failures.to_string().contains("do-not-expose"));
    assert!(failures.to_string().contains("307") && failures.to_string().contains("503"));
    server.abort();
}

#[tokio::test]
async fn restart_marks_uncertain_deliveries_without_replaying() {
    let db = store::Db::test().await;
    db.reserve(
        auth::Scope::All,
        input::Input {
            title: "title".into(),
            content: "body".into(),
            ..Default::default()
        }
        .normalize(false)
        .unwrap(),
        Arc::new(Semaphore::new(32)),
    )
    .await
    .unwrap();
    let db = db.reopen().await;
    let history = db.history(Default::default()).await.unwrap();
    assert_eq!(history.total, 1);
    assert_eq!(history.items[0].status, "failed");
}

#[tokio::test]
async fn reopening_preserves_channels_messages_and_singleton_defaults() {
    let mut db = store::Db::test().await;
    db.run(async |tx| {
        tx.batch_execute(
            "INSERT INTO channels(name,kind,secret) VALUES('原通道','bark','private-device');
             INSERT INTO messages(channel_id,channel,kind,title,content,status)
             VALUES(2,'原通道','bark','历史','已送达','success')",
        )
        .await?;
        Ok(())
    })
    .await
    .unwrap();
    for _ in 0..2 {
        db = db.reopen().await;
        let channels = db.channels().await.unwrap();
        assert_eq!(channels.len(), 2);
        assert_eq!(channels[1].id, 2);
        assert_eq!(channels[1].secret, "private-device");
        let page = db.history(Default::default()).await.unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].content, "已送达");
        assert_eq!(page.items[0].status, "success");
        db.read(async |tx| {
            let count: i64 = tx
                .query_one("SELECT count(*) FROM status_pages", &[])
                .await?
                .try_get(0)?;
            assert_eq!(count, 1);
            Ok(())
        })
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn group_membership_is_stable_and_secrets_are_write_only() {
    let site = Site::new(false).await;
    site.call("POST","/api/channels",json!({"name":"test","kind":"feishu","secret":"https://open.feishu.cn/open-apis/bot/v2/hook/test","signing_key":"private-key","note":"监控","enabled":true}),201).await;
    for ids in [vec![], vec![1, 1]] {
        let members: Vec<_> = ids.iter().map(|id| json!({"id":id})).collect();
        site.call(
            "POST",
            "/api/channels",
            json!({"name":"g","kind":"group","members":members,"enabled":true}),
            400,
        )
        .await;
    }
    let data =
        json!({"name":"g","kind":"group","members":[{"id":1},{"id":2,"to":"@all"}],"enabled":true});
    let group = site.call("POST", "/api/channels", data, 201).await;
    assert_eq!(group["members"][1]["to"], "@all");
    site.call(
        "POST",
        "/api/channels",
        json!({"name":"gg","kind":"group","members":[{"id":3}],"enabled":true}),
        400,
    )
    .await;
    site.call("DELETE", "/api/channels/2", Value::Null, 400)
        .await;
    let token = site
        .call("POST", "/api/channels/2/token", Value::Null, 200)
        .await;
    let res = site.call("GET", "/api/channels", Value::Null, 200).await;
    assert!(res[1]["has_token"] == true && res[1]["signed"] == true);
    for key in [
        "private-key",
        "/v2/hook/test",
        token["token"].as_str().unwrap(),
    ] {
        assert!(!res.to_string().contains(key))
    }
    site.call("DELETE", "/api/channels/2/token", Value::Null, 204)
        .await;
    site.call("DELETE", "/api/channels/3", Value::Null, 204)
        .await;
    site.call("DELETE", "/api/channels/2", Value::Null, 204)
        .await;
}
mod dispatch;
mod records;
mod transports;

#[test]
fn generated_admin_is_private_and_persistent() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("admin.token");
    auth::Auth::load(dir.path()).unwrap();
    let first = std::fs::read_to_string(&file).unwrap();
    assert_eq!(first.len(), 64);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
    auth::Auth::load(dir.path()).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), first);
    std::fs::write(&file, "invalid").unwrap();
    assert!(auth::Auth::load(dir.path()).is_err());
}

#[tokio::test]
async fn global_push_key_is_private_rotatable_and_revocable() {
    let site = Site::new(false).await;
    let url = "/api/push-token";
    let next = format!("push_{}", auth::random_key().unwrap());
    for method in ["GET", "PUT", "DELETE"] {
        assert_eq!(
            site.request(
                method,
                url,
                PUSH,
                "application/json",
                &json!({"token":next}).to_string()
            )
            .await
            .status(),
            401
        );
    }
    assert_eq!(
        site.call("GET", url, Value::Null, 200).await,
        json!({"enabled":true})
    );
    site.call("PUT", url, json!({"token":ADMIN}), 400).await;
    site.call("PUT", url, json!({"token":next}), 204).await;
    let send = async |key: String| {
        site.request("GET", "/push?content=test", &key, "", "")
            .await
            .status()
    };
    assert_eq!(send(PUSH.into()).await, 401);
    assert_eq!(send(next.clone()).await, 200);
    site.call("DELETE", url, Value::Null, 204).await;
    assert_eq!(send(next).await, 401);
    assert_eq!(
        site.call("GET", url, Value::Null, 200).await,
        json!({"enabled":false})
    );
}

mod retry;
