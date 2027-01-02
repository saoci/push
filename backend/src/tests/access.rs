use super::dispatch::reply;
use super::*;
use axum::{extract::ConnectInfo, http::HeaderMap};
use std::{
    net::{IpAddr, SocketAddr},
    sync::atomic::{AtomicUsize, Ordering},
};
use tokio::{
    sync::Notify,
    time::{Duration, timeout},
};

fn policy(name: &str, channel: Option<i64>) -> Value {
    json!({"name":name, "channel_id":channel, "can_send":true, "can_status":true, "can_retry":true,
        "rpm":120, "expires_at":null, "enabled":true})
}

#[tokio::test]
async fn credential_rejections_keep_http_status_without_echoing_input() {
    let site = Site::new(false).await;
    let bad = r#"{"enabled":"private-input","secret":"private-input"}"#;
    for (key, mime, body, expected) in [
        ("", "application/json", bad, 401),
        ("session", "text/plain", bad, 415),
        ("session", "application/json", "{", 400),
        ("session", "application/json", bad, 422),
        ("session", "application/json", &"x".repeat(65537), 413),
    ] {
        let response = site.request("POST", "/api/channels", key, mime, body).await;
        assert_eq!(response.status(), expected);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(
            response.headers()[header::X_CONTENT_TYPE_OPTIONS],
            "nosniff"
        );
        if expected != 401 {
            assert!(
                response.headers()[header::CONTENT_TYPE]
                    .to_str()
                    .unwrap()
                    .starts_with("text/plain")
            );
        }
        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("private-input"));
    }
}

async fn issue(site: &Site, p: Value) -> String {
    site.call("POST", "/api/tokens", p, 201).await["token"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn keyed(
    site: &Site,
    path: &str,
    token: &str,
    key: &str,
    body: Value,
    expected: &[u16],
) -> Value {
    let mut req = Request::builder()
        .method("POST")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header("idempotency-key", key);
    if token == "session" {
        req = req
            .header(header::COOKIE, &site.cookie)
            .header("x-gateway-client", "web");
    } else if !token.is_empty() {
        req = req.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = site
        .router
        .clone()
        .oneshot(req.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let data = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    assert!(
        expected.contains(&status.as_u16()),
        "unexpected {status}: {}",
        String::from_utf8_lossy(&data)
    );
    serde_json::from_slice(&data).unwrap()
}

#[tokio::test]
async fn idempotent_concurrent_delivery_contacts_the_target_once() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let count = Arc::new(AtomicUsize::new(0));
    let arrived = Arc::new(Notify::new());
    let resume = Arc::new(Notify::new());
    let endpoint = {
        let (count, arrived, resume) = (count.clone(), arrived.clone(), resume.clone());
        Router::new().fallback(post(move || {
            let (count, arrived, resume) = (count.clone(), arrived.clone(), resume.clone());
            async move {
                if count.fetch_add(1, Ordering::SeqCst) == 0 {
                    arrived.notify_one();
                    resume.notified().await;
                }
                StatusCode::NO_CONTENT
            }
        }))
    };
    let task = tokio::spawn(async move { axum::serve(listener, endpoint).await.unwrap() });
    let site = Site::new(true).await;
    site.call(
        "POST",
        "/api/channels",
        json!({"name":"service","kind":"webhook","enabled":true,"secret":url}),
        201,
    )
    .await;
    let mut cfg = site.call("GET", "/api/settings", Value::Null, 200).await;
    cfg["share"] = json!(true);
    cfg["base_url"] = json!("https://gateway.example");
    site.call("PUT", "/api/settings", cfg, 200).await;
    let body = json!({"content":"payload","channel":" service "});
    let first = keyed(&site, "/push", PUSH, "event-1", body.clone(), &[200]);
    let duplicate = async {
        timeout(Duration::from_secs(4), arrived.notified())
            .await
            .unwrap();
        let pending = keyed(
            &site,
            "/push",
            PUSH,
            "event-1",
            json!({"content":"payload","channels":["service"]}),
            &[202],
        )
        .await;
        resume.notify_one();
        pending
    };
    let (first, pending) = tokio::join!(first, duplicate);
    assert_eq!(first["replayed"], false);
    assert!(
        first["results"][0]["share_url"]
            .as_str()
            .unwrap()
            .starts_with("https://gateway.example/message/")
    );
    assert_eq!(pending["replayed"], true);
    assert_eq!(pending["uuid"], first["uuid"]);
    assert_eq!(pending["results"][0]["status"], "pending");
    let replay = keyed(&site, "/push", PUSH, "event-1", body.clone(), &[200]).await;
    assert_eq!(replay["results"][0]["status"], "success");
    assert_eq!(replay["uuid"], first["uuid"]);
    assert!(replay["results"][0]["share_url"].is_null());
    for changed in [
        json!({"content":"other","channel":"service"}),
        json!({"content":"payload","channel":"service","async":true}),
        json!({"content":"payload","channel":"service","to":"other"}),
    ] {
        keyed(&site, "/push", PUSH, "event-1", changed, &[409]).await;
    }
    site.call("DELETE", "/api/messages/1", Value::Null, 204)
        .await;
    let deleted = keyed(&site, "/push", PUSH, "event-1", body, &[410]).await;
    assert_eq!(deleted["success"], false);
    assert_eq!(deleted["uuid"], first["uuid"]);
    assert_eq!(count.load(Ordering::SeqCst), 1);
    task.abort();
    let _ = task.await;
}

#[tokio::test]
async fn normalized_requests_share_keys_only_with_their_issuer() {
    let site = Site::new(false).await;
    let key = "deployment-724-plain-key";
    let same = json!({"content":"release","render_mode":"raw"});
    let strict = keyed(&site, "/push", PUSH, key, same.clone(), &[200]).await;
    let compat = keyed(
        &site,
        "/push/admin",
        PUSH,
        key,
        json!({"Content":"release","Format":"raw"}),
        &[200],
    )
    .await;
    assert_eq!(strict["uuid"], compat["uuid"]);
    assert_eq!(compat["replayed"], true);
    let admin = keyed(&site, "/api/send", "session", key, same.clone(), &[200]).await;
    assert_ne!(strict["uuid"], admin["uuid"]);
    let again = keyed(&site, "/api/send", "session", key, same.clone(), &[200]).await;
    assert_eq!(again["uuid"], admin["uuid"]);
    let hook = site
        .call(
            "POST",
            "/api/webhooks",
            json!({"name":"ci", "enabled":true, "channel_id":null,
        "fields":{"value":"content"}, "template":{"content":"$value"}}),
            201,
        )
        .await;
    let url = format!("/webhook/{}", hook["key"].as_str().unwrap());
    let called = keyed(&site, &url, "", key, same.clone(), &[200]).await;
    assert_ne!(called["uuid"], strict["uuid"]);
    let called_again = keyed(&site, &url, "", key, same.clone(), &[200]).await;
    assert_eq!(called_again["uuid"], called["uuid"]);
    assert_eq!(called_again["replayed"], true);
    assert!(called_again.get("results").is_none());
    let channel = site
        .call("POST", "/api/channels/1/token", Value::Null, 200)
        .await;
    let token = channel["token"].as_str().unwrap();
    let own = keyed(&site, "/push", token, key, same.clone(), &[200]).await;
    assert_ne!(own["uuid"], strict["uuid"]);
    site.call("DELETE", "/api/channels/1/token", Value::Null, 204)
        .await;
    keyed(&site, "/push", token, key, same, &[401]).await;
    assert_eq!(site.list().await["total"], 4);
    let count: i64 = site
        .db
        .read(async |db| {
            Ok(db
                .query_one(
                    "SELECT count(*) FROM idempotency
                     WHERE length(key_hash)=64 AND length(fingerprint)=64
                     AND strpos(key_hash,$1)=0 AND strpos(fingerprint,$1)=0",
                    &[&key],
                )
                .await?
                .try_get(0)?)
        })
        .await
        .unwrap();
    assert_eq!(count, 4);
}

#[tokio::test]
async fn invalid_and_nonpersistent_requests_never_reserve_keys() {
    let site = Site::new(false).await;
    let body = json!({"content":"hello"});
    for bad in ["", "with space", "a,b", &"k".repeat(129)] {
        keyed(&site, "/push", PUSH, bad, body.clone(), &[400]).await;
    }
    let req = Request::builder()
        .method("POST")
        .uri("/push")
        .header(header::AUTHORIZATION, format!("Bearer {PUSH}"))
        .header("idempotency-key", "a")
        .header("idempotency-key", "b")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        site.router.clone().oneshot(req).await.unwrap().status(),
        400
    );
    keyed(
        &site,
        "/push",
        PUSH,
        "same",
        json!({"content":"hello","channel":"missing"}),
        &[404],
    )
    .await;
    let ok = keyed(&site, "/push", PUSH, "same", body.clone(), &[200]).await;
    assert_eq!(ok["replayed"], false);
    site.call("POST","/api/channels",json!({"kind":"websocket","name":"offline","enabled":true,"secret":"random-key-test-credentials-123"}),201).await;
    site.call("PUT", "/api/channels/2/default", Value::Null, 204)
        .await;
    let stale = keyed(&site, "/push", PUSH, "same", body.clone(), &[200]).await;
    assert_eq!(ok["uuid"], stale["uuid"]);
    assert_eq!(stale["results"][0]["kind"], "inbox");
    let mut cfg = site.call("GET", "/api/settings", Value::Null, 200).await;
    assert_eq!(cfg["idempotency_hours"], 24);
    cfg["persist"] = json!(false);
    for hours in [0, 169] {
        cfg["idempotency_hours"] = json!(hours);
        site.call("PUT", "/api/settings", cfg.clone(), 400).await;
    }
    cfg["idempotency_hours"] = json!(3);
    site.call("PUT", "/api/settings", cfg, 200).await;
    keyed(&site, "/push", PUSH, "new", body, &[400]).await;
    assert_eq!(site.list().await["total"], 1);
}

#[tokio::test]
async fn restart_preserves_pending_keys_until_the_last_claim_finishes() {
    let db = store::Db::test().await;
    db.run(async |tx| {
        tx.execute(
            "INSERT INTO push_token VALUES(1,$1)",
            &[&auth::digest(PUSH)],
        )
        .await?;
        Ok(())
    })
    .await
    .unwrap();
    let plan = || {
        let mut plan = input::Input {
            content: "preserve".into(),
            asynchronous: true,
            ..Default::default()
        }
        .normalize(false)
        .unwrap();
        plan.idempotency = Some("event".into());
        plan
    };
    let scope = || auth::Scope::Global(auth::digest(PUSH));
    let cap = Arc::new(Semaphore::new(1));
    let first = {
        let mut cfg = db.settings().await.unwrap();
        cfg.idempotency_hours = 2;
        db.configure(cfg).await.unwrap();
        let batch = db.reserve(scope(), plan(), cap.clone()).await.unwrap();
        db.run(async |db| {
            let ttl: i64 = db
                .query_one(
                    "SELECT expires_at-$1::bigint FROM idempotency",
                    &[&store::now()],
                )
                .await?
                .try_get(0)?;
            assert!((7190..=7200).contains(&ttl));
            db.execute(
                "UPDATE idempotency SET expires_at=$1",
                &[&(store::now() - 1)],
            )
            .await?;
            Ok(())
        })
        .await
        .unwrap();
        batch.uuid
    };
    let db = db.reopen().await;
    db.prune().await.unwrap();
    let replay = db.reserve(scope(), plan(), cap.clone()).await.unwrap();
    assert!(replay.jobs.is_empty());
    assert_eq!(replay.uuid, first);
    assert_eq!(replay.replay.unwrap()[0].status, "queued");
    let job = db.claim().await.unwrap().unwrap();
    assert!(db.claim().await.unwrap().is_none());
    db.prune().await.unwrap();
    let replay = db.reserve(scope(), plan(), cap.clone()).await.unwrap();
    assert_eq!(replay.replay.unwrap()[0].status, "pending");
    db.finish(job.message, None).await.unwrap();
    db.prune().await.unwrap();
    db.read(async |conn| {
        let count: i64 = conn
            .query_one("SELECT count(*) FROM idempotency", &[])
            .await?
            .try_get(0)?;
        assert_eq!(count, 0);
        Ok(())
    })
    .await
    .unwrap();
    let next = db.reserve(scope(), plan(), cap).await.unwrap();
    assert_ne!(next.uuid, first);
    assert!(next.replay.is_none());
}

#[tokio::test]
async fn independent_keys_cannot_read_or_retry_other_issuers_or_change_their_route() {
    let site = Site::new(false).await;
    site.call("POST","/api/channels",json!({"kind":"websocket","name":"desktop","enabled":true,"secret":"this-credential-is-for-tests"}),201).await;
    site.call(
        "POST",
        "/api/channels",
        json!({"kind":"group","name":"team","enabled":true,
        "members":[{"id":2,"to":"group-secret"}]}),
        201,
    )
    .await;
    let mut rule = policy("ci", Some(3));
    let first = issue(&site, rule.clone()).await;
    let second = issue(&site, policy("nas", Some(3))).await;
    let global = issue(&site, policy("global", None)).await;
    let body = json!({"content":"hello"});
    reply(
        &site,
        "POST",
        "/push",
        &first,
        json!({"content":"hello","channel":"desktop"}),
        401,
    )
    .await;
    reply(
        &site,
        "POST",
        "/push",
        &first,
        json!({"content":"hello","to":"a"}),
        403,
    )
    .await;
    let doc = keyed(&site, "/push", &first, "release", body.clone(), &[502]).await;
    assert!(doc["results"][0]["to"] == "");
    assert!(!doc.to_string().contains("group-secret"));
    let replay = keyed(&site, "/push", &first, "release", body.clone(), &[502]).await;
    assert!(!replay.to_string().contains("group-secret"));
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["uuid"], doc["uuid"]);
    let uuid = doc["uuid"].as_str().unwrap();
    let status = format!("/api/message/status/{uuid}");
    let retry = format!("/api/message/{uuid}/retry");
    for other in [&second, &global] {
        reply(&site, "GET", &status, other, Value::Null, 404).await;
        assert_eq!(
            site.request("POST", &retry, other, "", "").await.status(),
            404
        );
    }
    let own = keyed(&site, "/push", &second, "release", body.clone(), &[502]).await;
    assert_ne!(own["uuid"], doc["uuid"]);
    let fixed = reply(&site, "GET", &status, &first, Value::Null, 200).await;
    assert_eq!(fixed["status"], 3);
    assert!(!fixed.to_string().contains("group-secret"));
    rule["channel_id"] = Value::Null;
    site.call("PUT", "/api/tokens/1", rule.clone(), 400).await;
    rule["channel_id"] = json!(3);
    rule["can_send"] = json!(false);
    rule["can_retry"] = json!(false);
    site.call("PUT", "/api/tokens/1", rule.clone(), 204).await;
    reply(&site, "GET", &status, &first, Value::Null, 200).await;
    keyed(&site, "/push", &first, "release", body.clone(), &[403]).await;
    assert_eq!(
        site.request("POST", &retry, &first, "", "").await.status(),
        403
    );
    rule["can_status"] = json!(false);
    rule["can_retry"] = json!(true);
    rule["can_send"] = json!(true);
    site.call("PUT", "/api/tokens/1", rule.clone(), 204).await;
    reply(&site, "GET", &status, &first, Value::Null, 403).await;
    let invisible = keyed(&site, "/push", &first, "release", body.clone(), &[502]).await;
    assert_eq!(invisible["results"], json!([]));
    assert_eq!(invisible["queryable"], false);
    assert_eq!(
        site.request("POST", &retry, &first, "", "").await.status(),
        202
    );
    assert_eq!(
        site.request("POST", &retry, &first, "", "").await.status(),
        409
    );
    rule["enabled"] = json!(false);
    site.call("PUT", "/api/tokens/1", rule, 204).await;
    reply(&site, "POST", "/push", &first, body, 401).await;
    let listing = site.call("GET", "/api/tokens", Value::Null, 200).await;
    assert!(listing[2]["last_used_at"].is_number());
    for secret in [&first, &second, &global] {
        assert!(!listing.to_string().contains(secret.as_str()));
        assert!(!listing.to_string().contains(&auth::digest(secret)));
    }
}

#[tokio::test]
async fn rotation_revocation_expiry_and_channel_deletion_invalidate_credentials() {
    let site = Site::new(false).await;
    let rule = policy("automation", None);
    let first = issue(&site, rule.clone()).await;
    assert!(first.starts_with("key_"));
    let body = json!({"content":"release"});
    let msg = keyed(&site, "/push", &first, "event", body.clone(), &[200]).await;
    let path = format!("/api/message/status/{}", msg["uuid"].as_str().unwrap());
    let legacy = site.call("POST", "/push", body.clone(), 200).await;
    let legacy_path = format!("/api/message/status/{}", legacy["uuid"].as_str().unwrap());
    reply(&site, "GET", &legacy_path, &first, Value::Null, 404).await;
    reply(&site, "GET", &path, PUSH, Value::Null, 200).await;
    let second = site
        .call("POST", "/api/tokens/1/rotate", Value::Null, 200)
        .await;
    let second = second["token"].as_str().unwrap();
    assert_ne!(first, second);
    keyed(&site, "/push", &first, "event", body.clone(), &[401]).await;
    reply(&site, "GET", &path, second, Value::Null, 404).await;
    let via_path = keyed(
        &site,
        &format!("/{second}.send"),
        "",
        "event",
        body.clone(),
        &[200],
    )
    .await;
    assert_ne!(via_path["uuid"], msg["uuid"]);
    let stored: String = site
        .db
        .run(async |db| {
            Ok(db
                .query_one(
                    "UPDATE named_tokens SET expires_at=$1 WHERE id=1 RETURNING hash",
                    &[&store::now()],
                )
                .await?
                .try_get(0)?)
        })
        .await
        .unwrap();
    assert_eq!(stored, auth::digest(second));
    reply(&site, "POST", "/push", second, body.clone(), 401).await;
    let listed = site.call("GET", "/api/tokens", Value::Null, 200).await;
    assert_eq!(listed[0]["expired"], true);
    site.call("PUT", "/api/tokens/1", rule, 204).await;
    reply(&site, "POST", "/push", second, body.clone(), 200).await;
    site.call("DELETE", "/api/tokens/1", Value::Null, 204).await;
    reply(&site, "POST", "/push", second, body.clone(), 401).await;
    site.call(
        "POST",
        "/api/channels",
        json!({"kind":"group","name":"archive","enabled":true,"members":[{"id":1}]}),
        201,
    )
    .await;
    let scoped = issue(&site, policy("only-archive", Some(2))).await;
    site.call("DELETE", "/api/channels/2", Value::Null, 204)
        .await;
    reply(&site, "POST", "/push", &scoped, body, 401).await;
    assert_eq!(
        site.call("GET", "/api/tokens", Value::Null, 200).await,
        json!([])
    );
}

#[tokio::test]
async fn token_administration_requires_a_session_and_explicit_binding() {
    let site = Site::new(false).await;
    let mut absent = policy("ci", None);
    absent.as_object_mut().unwrap().remove("channel_id");
    assert_eq!(
        site.request(
            "POST",
            "/api/tokens",
            "session",
            "application/json",
            &absent.to_string()
        )
        .await
        .status(),
        422
    );
    reply(&site, "GET", "/api/tokens", PUSH, Value::Null, 401).await;
    reply(&site, "POST", "/api/tokens", PUSH, policy("x", None), 401).await;
    for (field, bad) in [
        ("rpm", json!(0)),
        ("rpm", json!(60001)),
        ("name", json!(" ")),
        ("expires_at", json!(1)),
    ] {
        let mut p = policy("ci", None);
        p[field] = bad;
        site.call("POST", "/api/tokens", p, 400).await;
    }
    let mut p = policy("ci", None);
    for name in ["can_send", "can_status", "can_retry"] {
        p[name] = json!(false);
    }
    site.call("POST", "/api/tokens", p, 400).await;
    site.call("POST", "/api/tokens", policy("ci", Some(222)), 404)
        .await;
    let first = issue(&site, policy("ci", Some(1))).await;
    site.call("POST", "/api/tokens", policy("CI", Some(1)), 409)
        .await;
    reply(&site, "GET", "/api/tokens", &first, Value::Null, 401).await;
    assert_eq!(
        site.request("POST", "/api/session", &first, "", "")
            .await
            .status(),
        401
    );
    let mut send_only = policy("send", Some(1));
    send_only["can_status"] = json!(false);
    send_only["can_retry"] = json!(false);
    let sender = issue(&site, send_only).await;
    let pushed = reply(
        &site,
        "POST",
        "/push",
        &sender,
        json!({"content":"hello"}),
        200,
    )
    .await;
    assert_eq!(pushed["persisted"], true);
    assert_eq!(pushed["queryable"], false);
    let key = site.request("GET", "/api/tokens", "cookie", "", "").await;
    assert_eq!(key.status(), 401);
}

#[test]
fn forwarded_sources_stop_at_the_nearest_untrusted_address() {
    let direct = runtime::Runtime::default();
    let behind = runtime::Runtime::with_proxies("127.0.0.1, 10.0.0.0/24, 2001:db8:1::/48").unwrap();
    let peer = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let outside: IpAddr = "198.51.100.7".parse().unwrap();
    let mut headers = HeaderMap::new();
    headers.append(
        "x-forwarded-for",
        "203.0.113.9, 198.51.100.7".parse().unwrap(),
    );
    headers.append(
        "x-forwarded-for",
        "10.0.0.1, 2001:db8:1::1".parse().unwrap(),
    );
    assert_eq!(direct.source_ip(peer, &headers), peer);
    assert_eq!(behind.source_ip(peer, &headers), outside);
    let client: IpAddr = "192.0.2.20".parse().unwrap();
    assert_eq!(behind.source_ip(client, &headers), client);
    headers.insert(
        "x-forwarded-for",
        "::ffff:198.51.100.7, 10.0.0.2".parse().unwrap(),
    );
    assert_eq!(behind.source_ip(peer, &headers), outside);
    for value in [
        "203.0.113.4, invalid",
        "203.0.113.4, ,10.0.0.1",
        "10.0.0.3",
        "",
    ] {
        headers.insert("x-forwarded-for", value.parse().unwrap());
        assert_eq!(behind.source_ip(peer, &headers), peer);
    }
    for invalid in ["0.0.0.0/0", "::/0", "bad.host", "127.0.0.1,", "10.1.0.1/16"] {
        assert!(runtime::Runtime::with_proxies(invalid).is_err());
    }
}

async fn proxy_request(site: &Site, key: &str, xff: &str) -> StatusCode {
    let peer: SocketAddr = "127.0.0.1:55555".parse().unwrap();
    let req = Request::builder()
        .method("POST")
        .uri("/push")
        .extension(ConnectInfo(peer))
        .header("x-forwarded-for", xff)
        .header(header::AUTHORIZATION, format!("Bearer {key}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({"content":"test"}).to_string()))
        .unwrap();
    site.router.clone().oneshot(req).await.unwrap().status()
}

#[tokio::test]
async fn trusted_source_and_credential_limits_are_independent() {
    let behind = runtime::Runtime::with_proxies("127.0.0.1,10.0.0.0/24").unwrap();
    let site = Site::with_runtime(false, Default::default(), behind).await;
    let mut cfg = site.call("GET", "/api/settings", Value::Null, 200).await;
    cfg["rpm"] = json!(2);
    site.call("PUT", "/api/settings", cfg, 200).await;
    let mut restricted = policy("restricted", Some(1));
    restricted["rpm"] = json!(1);
    let one = issue(&site, restricted).await;
    let two = issue(&site, policy("regular", Some(1))).await;
    assert_eq!(
        proxy_request(&site, &one, "198.51.100.1,10.0.0.5").await,
        200
    );
    assert_eq!(
        proxy_request(&site, &one, "198.51.100.2,10.0.0.5").await,
        429
    );
    assert_eq!(
        proxy_request(&site, &two, "198.51.100.1,10.0.0.5").await,
        200
    );
    assert_eq!(
        proxy_request(&site, &two, "192.0.2.6,198.51.100.1,10.0.0.5").await,
        429
    );
    assert_eq!(
        proxy_request(&site, &two, "198.51.100.2,10.0.0.5").await,
        200
    );
    assert_eq!(proxy_request(&site, PUSH, "198.51.100.3").await, 200);
    assert_eq!(proxy_request(&site, PUSH, "198.51.100.4").await, 200);
    assert_eq!(proxy_request(&site, PUSH, "198.51.100.5").await, 429);
    assert_eq!(site.list().await["total"], 5);
}

#[tokio::test]
async fn rejected_admission_does_not_consume_the_key_or_duplicate_delivery() {
    let db = store::Db::test().await;
    let plan = || {
        let mut plan = input::Input {
            content: "hello".into(),
            ..Default::default()
        }
        .normalize(false)
        .unwrap();
        plan.idempotency = Some("same-key".into());
        plan
    };
    let blocked = Arc::new(Semaphore::new(0));
    assert!(matches!(
        db.reserve(auth::Scope::All, plan(), blocked.clone()).await,
        Err(Error(StatusCode::TOO_MANY_REQUESTS, _))
    ));
    assert_eq!(db.history(Default::default()).await.unwrap().total, 0);
    let available = Arc::new(Semaphore::new(1));
    let admitted = db
        .reserve(auth::Scope::All, plan(), available)
        .await
        .unwrap();
    assert_eq!(admitted.jobs.len(), 1);
    let replay = db.reserve(auth::Scope::All, plan(), blocked).await.unwrap();
    assert!(replay.jobs.is_empty());
    assert_eq!(admitted.uuid, replay.uuid);
    assert_eq!(db.history(Default::default()).await.unwrap().total, 1);
}

#[tokio::test]
async fn a_partly_deleted_batch_never_replays_as_a_success() {
    let site = Site::new(false).await;
    site.call(
        "POST",
        "/api/channels",
        json!({"kind":"websocket","name":"desktop","enabled":true,
        "secret":"test-offline-channel-secret"}),
        201,
    )
    .await;
    let body = json!({"content":"hello","channels":["desktop","本地收件箱"]});
    let first = keyed(&site, "/push", PUSH, "partial", body.clone(), &[502]).await;
    let failed = first["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["status"] == "failed")
        .unwrap();
    site.call(
        "DELETE",
        &format!("/api/messages/{}", failed["id"]),
        Value::Null,
        204,
    )
    .await;
    let replay = keyed(&site, "/push", PUSH, "partial", body, &[410]).await;
    assert_eq!(replay["uuid"], first["uuid"]);
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["success"], false);
    assert_eq!(replay["results"], json!([]));
    assert_eq!(site.list().await["total"], 1);
}

#[tokio::test]
async fn replay_of_an_async_send_with_no_status_scope_only_confirms_acceptance() {
    let site = Site::new(false).await;
    site.call("POST","/api/channels",json!({"name":"offline","kind":"websocket","secret":"offline-named-test-secret","enabled":true}),201).await;
    let mut send = policy("send-only", Some(2));
    send["can_status"] = json!(false);
    send["can_retry"] = json!(false);
    let token = issue(&site, send).await;
    let body = json!({"content":"hello","async":true});
    let first = keyed(&site, "/push", &token, "async", body.clone(), &[202]).await;
    timeout(Duration::from_secs(4), async {
        while site.list().await["items"][0]["status"] != "failed" {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let replay = keyed(&site, "/push", &token, "async", body, &[202]).await;
    assert_eq!(replay["uuid"], first["uuid"]);
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["success"], true);
    assert_eq!(replay["persisted"], true);
    assert_eq!(replay["queryable"], false);
    assert_eq!(replay["results"], json!([]));
    assert_eq!(site.list().await["total"], 1);
}
