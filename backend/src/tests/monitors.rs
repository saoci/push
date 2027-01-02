use super::*;
use tokio::time::{Duration, sleep, timeout};

const MONITORS: &str = "/api/monitors";
const FIRST: &str = "/api/monitors/1";

async fn detail(site: &Site) -> Value {
    site.call("GET", FIRST, Value::Null, 200).await
}

async fn wait_for(site: &Site, ready: impl Fn(&Value) -> bool) -> Value {
    timeout(Duration::from_secs(6), async {
        loop {
            let item = detail(site).await;
            if ready(&item) {
                return item;
            }
            sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .expect("monitor did not reach expected state")
}

async fn public_items(site: &Site) -> Value {
    dispatch::reply(site, "GET", "/api/status", "", Value::Null, 200).await["items"].clone()
}

async fn expire_heartbeat(site: &Site) {
    site.db
        .run(async |db| {
            db.execute("UPDATE monitors SET next_at=1 WHERE id=1", &[])
                .await?;
            Ok(())
        })
        .await
        .unwrap();
}

async fn beat(site: &Site, key: &str, expected: u16) {
    let path = format!("/heartbeat/{key}");
    assert_eq!(
        site.request("POST", &path, "", "", "").await.status(),
        expected
    );
}

#[tokio::test]
async fn administration_requires_a_session_and_rejects_local_targets_by_default() {
    let site = Site::new(false).await;
    for (method, path) in [
        ("GET", MONITORS),
        ("POST", MONITORS),
        ("GET", FIRST),
        ("PUT", FIRST),
        ("DELETE", FIRST),
        ("GET", "/api/monitors/summary"),
        ("GET", "/api/monitors/stream"),
        ("POST", "/api/monitors/1/check"),
        ("POST", "/api/monitors/1/rotate"),
        ("POST", "/api/monitors/1/test"),
        ("POST", "/api/monitors/preview"),
        ("PUT", "/api/monitors/1/mute"),
        ("PUT", "/api/monitors/1/pause"),
    ] {
        for key in ["", PUSH, "cookie"] {
            assert_eq!(
                site.request(method, path, key, "", "").await.status(),
                401,
                "{method} {path}"
            );
        }
    }
    for mut body in [
        json!({"kind":"tcp","target":"127.0.0.1:80"}),
        json!({"kind":"tcp","target":"[::1]:80"}),
        json!({"kind":"tcp","target":"example.com:0"}),
        json!({"kind":"http","target":"http://localhost:3000/healthz"}),
        json!({"kind":"http","target":"https://user:pass@example.com/"}),
        json!({"kind":"heartbeat","interval":0}),
        json!({"kind":"heartbeat","failures":0}),
        json!({"kind":"heartbeat","cert_days":1}),
        json!({"kind":"heartbeat","assertion":{"kind":"keyword","text":"ready"}}),
        json!({"kind":"heartbeat","maintenance":{"start":60,"end":60}}),
        json!({"kind":"heartbeat","alert_content":"$target"}),
        json!({"target":"http://example.com","cert_days":30}),
        json!({"target":"https://example.com","cert_days":366}),
        json!({"target":"https://example.com","assertion":{"kind":"json","path":"a..b","equals":true}}),
    ] {
        body["name"] = json!("rejected");
        site.call("POST", MONITORS, body, 400).await;
    }
    assert_eq!(
        site.call("GET", MONITORS, Value::Null, 200).await,
        json!([])
    );
}

#[tokio::test]
async fn summary_aggregates_checks_across_monitors_at_local_day_boundaries() {
    let site = Site::new(false).await;
    let path = "/api/monitors/summary?edges=";
    for edges in ["", "1", "0,0", "1,0", "0,93601", "a,b"] {
        site.call("GET", &format!("{path}{edges}"), Value::Null, 400)
            .await;
    }
    let start = store::now() / 3600 * 3600 - 4 * 86400;
    let edges = [
        start,
        start + 23 * 3600,
        start + 48 * 3600,
        start + 72 * 3600,
    ];
    let url = format!("{path}{},{},{},{}", edges[0], edges[1], edges[2], edges[3]);
    let summary = site.call("GET", &url, Value::Null, 200).await;
    assert_eq!(summary["days"], json!([[0, 0], [0, 0], [0, 0]]));
    for name in ["one", "two"] {
        site.call(
            "POST",
            MONITORS,
            json!({"kind":"heartbeat","name":name}),
            201,
        )
        .await;
    }
    site.db
        .run(async |db| {
            db.execute(
                "INSERT INTO monitor_stats(monitor_id,period,start,successes,total)
             VALUES (1,3600,$1,1,2), (2,3600,$1,3,3), (1,86400,$1,1,2),
                    (2,3600,$2,0,1), (2,3600,$3,1,1)",
                &[&start, &edges[1], &edges[3]],
            )
            .await?;
            db.execute(
                "INSERT INTO monitor_checks(monitor_id,at,ok)
             VALUES (1,$1,true), (1,$2,false)",
                &[&start, &(start + 1800)],
            )
            .await?;
            Ok(())
        })
        .await
        .unwrap();
    let summary = site.call("GET", &url, Value::Null, 200).await;
    assert_eq!(summary["unknown"], 2);
    assert_eq!(summary["days"], json!([[4, 5], [0, 1], [0, 0]]));
    let url = format!("{path}{start},{},{}", start + 1800, start + 3600);
    let summary = site.call("GET", &url, Value::Null, 200).await;
    assert_eq!(summary["days"], json!([[1, 1], [3, 4]]));
}

#[tokio::test]
async fn maintenance_is_public_but_rules_are_private_and_preview_has_no_side_effects() {
    let site = Site::new(false).await;
    let at = dispatch::reply(&site, "GET", "/api/status", "", Value::Null, 200).await["at"]
        .as_i64()
        .unwrap();
    let cfg = json!({
        "name":"internal","kind":"heartbeat","public_name":"Jobs",
        "maintenance":{"start":at - 5,"end":at + 3600},
        "alert_title":"Ops · $event","alert_content":"$name / $time"
    });
    let created = site.call("POST", MONITORS, cfg, 201).await;
    beat(&site, created["key"].as_str().unwrap(), 204).await;
    site.call("POST", "/api/monitors/1/check", Value::Null, 409)
        .await;
    site.call("PUT", "/api/monitors/1/mute", json!({"until":at - 10}), 400)
        .await;
    site.call(
        "PUT",
        "/api/monitors/1/mute",
        json!({"until":at + 900}),
        204,
    )
    .await;
    let info = detail(&site).await;
    assert_eq!(info["config"]["mute_until"], at + 900);
    assert_eq!(info["checks"], json!([]));
    assert!(info["next_at"].is_null());
    assert_eq!(
        public_items(&site).await,
        json!([{
            "name":"Jobs","kind":"heartbeat","status":"maintenance","day":[0,0],"days":[]
        }])
    );
    site.call("PUT", "/api/monitors/1/mute", json!({"until":0}), 204)
        .await;
    assert!(detail(&site).await["config"]["mute_until"].is_null());
    let body = site.call("POST","/api/monitors/preview",json!({
        "name":"internal","kind":"certificate","alert_title":"$name · $event","alert_content":"$expires"
    }),200).await;
    assert_eq!(body["title"], "internal · 证书即将到期");
    assert!(body["content"].as_str().unwrap().ends_with(" UTC"));
    assert_eq!(site.list().await["total"], 0);
    assert_eq!(detail(&site).await["alerts"], json!([]));
}

#[tokio::test]
async fn anonymous_status_is_opt_in_and_never_serializes_private_monitor_fields() {
    let site = Site::new(false).await;
    let mut cfg = json!({"kind":"heartbeat","name":"internal","channel_id":1});
    let created = site.call("POST", MONITORS, cfg.clone(), 201).await;
    let key = created["key"].as_str().unwrap();
    beat(&site, key, 204).await;
    site.call(
        "POST",
        MONITORS,
        json!({"kind":"heartbeat","name":"hidden"}),
        201,
    )
    .await;
    assert_eq!(public_items(&site).await, json!([]));
    assert_eq!(
        site.call("GET", "/api/monitors/summary", Value::Null, 200)
            .await,
        json!({"up":1,"unknown":1,"paused":0,"down":0,"maintenance":0})
    );
    cfg["revision"] = detail(&site).await["config"]["revision"].clone();
    cfg["public_name"] = json!("Backup");
    let updated = site.call("PUT", FIRST, cfg.clone(), 200).await;
    assert!(updated["key"].is_null());
    let info = detail(&site).await;
    assert!(!info.to_string().contains(key));
    let at = info["state"]["last_beat"].as_i64().unwrap();
    assert_eq!(
        public_items(&site).await,
        json!([{
            "kind":"heartbeat","name":"Backup","status":"up",
            "day":[1,1],"days":[[at/86400*86400,1,1]]
        }])
    );
    cfg["revision"] = info["config"]["revision"].clone();
    cfg["public_name"] = json!("  ");
    site.call("PUT", FIRST, cfg, 200).await;
    assert_eq!(public_items(&site).await, json!([]));
}

#[tokio::test]
async fn heartbeat_rotation_pause_expiry_and_recovery_follow_the_current_key() {
    let site = Site::new(false).await;
    let created = site
        .call(
            "POST",
            MONITORS,
            json!({"kind":"heartbeat","name":"backup","interval":3600,"grace":60}),
            201,
        )
        .await;
    let old = created["key"].as_str().unwrap();
    let rotated = site
        .call("POST", "/api/monitors/1/rotate", Value::Null, 200)
        .await;
    let key = rotated["key"].as_str().unwrap();
    assert_ne!(old, key);
    beat(&site, old, 404).await;
    beat(&site, key, 204).await;
    let info = detail(&site).await;
    assert_eq!(
        info["next_at"].as_i64().unwrap() - info["state"]["last_beat"].as_i64().unwrap(),
        3660
    );
    site.call("POST", "/api/monitors/1/check", Value::Null, 400)
        .await;
    site.call("PUT", "/api/monitors/1/pause", json!({"paused":true}), 204)
        .await;
    beat(&site, key, 404).await;
    let paused = detail(&site).await;
    assert!(paused["next_at"].is_null());
    assert_eq!(paused["state"]["status"], "paused");
    site.call("PUT", "/api/monitors/1/pause", json!({"paused":false}), 204)
        .await;
    beat(&site, key, 204).await;

    // Advance the scheduled deadline without sleeping through a full backup period.
    expire_heartbeat(&site).await;
    let down = wait_for(&site, |m| m["state"]["status"] == "down").await;
    assert_eq!(down["incidents"][0]["reason"], "心跳超时");
    assert_eq!(down["alerts"][0]["kind"], "down");
    beat(&site, key, 204).await;
    let up = detail(&site).await;
    assert_eq!(up["state"]["status"], "up");
    assert_eq!(up["incidents"][0]["resolution"], "recovered");
    assert_eq!(up["alerts"][0]["kind"], "recovery");
    site.call("DELETE", FIRST, Value::Null, 204).await;
    beat(&site, key, 404).await;
    site.call("GET", FIRST, Value::Null, 404).await;
    site.db
        .read(async |db| {
            for table in [
                "monitor_checks",
                "monitor_stats",
                "monitor_incidents",
                "monitor_alerts",
            ] {
                let count: i64 = db
                    .query_one(&format!("SELECT count(*) FROM {table}"), &[])
                    .await?
                    .try_get(0)?;
                assert_eq!(count, 0, "{table}");
            }
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn scheduled_http_probe_and_manual_checks_send_one_alert_per_transition() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let site = Site::new(true).await;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let target = format!(
        "http://{}/private?token=redact",
        listener.local_addr().unwrap()
    );
    let healthy = Arc::new(AtomicBool::new(false));
    let state = healthy.clone();
    let router = Router::new().route(
        "/private",
        get(move || async move {
            if state.load(Ordering::SeqCst) {
                StatusCode::NO_CONTENT
            } else {
                StatusCode::BAD_GATEWAY
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    site.call(
        "POST",
        MONITORS,
        json!({
            "name":"internal","public_name":"API","target":target,
            "interval":3600,"retry":3600,"failures":2,"recoveries":2
        }),
        201,
    )
    .await;
    let first = wait_for(&site, |m| m["checks"].as_array().unwrap().len() == 1).await;
    assert!(first["state"]["reason"].as_str().unwrap().contains("502"));
    assert_eq!(first["alerts"], json!([]));
    for (ok, status) in [
        (false, "down"),
        (false, "down"),
        (true, "down"),
        (true, "up"),
    ] {
        healthy.store(ok, Ordering::SeqCst);
        site.call("POST", "/api/monitors/1/check", Value::Null, 204)
            .await;
        let current = detail(&site).await;
        assert_eq!(current["state"]["status"], status);
        assert_eq!(
            public_items(&site).await,
            json!([{"name":"API","kind":"http","status":status,
                    "day":current["day"],"days":current["days"]}])
        );
    }
    let info = wait_for(&site, |m| {
        m["alerts"].as_array().unwrap().len() == 2
            && m["alerts"]
                .as_array()
                .unwrap()
                .iter()
                .all(|a| a["status"] == "success")
    })
    .await;
    assert_eq!(info["incidents"].as_array().unwrap().len(), 1);
    assert_eq!(info["incidents"][0]["resolution"], "recovered");
    assert_eq!(info["day"], json!([2, 5]));
    assert_eq!(info["checks"][4]["ok"], true);
    assert!(info["checks"][4]["ms"].is_number());
    let records = site.list().await;
    assert_eq!(records["total"], 2);
    assert!(!records.to_string().contains("redact"));
    for (i, kind) in ["recovery", "down"].into_iter().enumerate() {
        assert_eq!(info["alerts"][i]["kind"], kind);
        assert_eq!(records["items"][i]["uuid"], info["alerts"][i]["batch"]);
        assert_eq!(records["items"][i]["kind"], "inbox");
    }
    server.abort();
}

#[tokio::test]
async fn heartbeats_expire_while_all_probes_wait_for_tls_beyond_five_seconds() {
    use tokio::io::AsyncReadExt;
    let site = Site::new(true).await;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let url = format!("https://{}/", listener.local_addr().unwrap());
    site.call(
        "POST",
        MONITORS,
        json!({"name":"nightly","kind":"heartbeat","interval":3600}),
        201,
    )
    .await;
    for i in 0..16 {
        site.call(
            "POST",
            MONITORS,
            json!({"name":format!("web {i}"),"target":url,"timeout":20}),
            201,
        )
        .await;
    }
    let mut peers = Vec::new();
    for _ in 0..16 {
        let (peer, _) = timeout(Duration::from_secs(6), listener.accept())
            .await
            .unwrap()
            .unwrap();
        peers.push(peer);
    }
    expire_heartbeat(&site).await;
    let heartbeat = wait_for(&site, |m| m["state"]["status"] == "down");
    // A client with the delivery timeout closes this socket after five seconds.
    // The monitor's 20-second budget must keep the stalled handshake alive.
    let mut hello = Vec::new();
    let open = timeout(Duration::from_secs(6), peers[0].read_to_end(&mut hello));
    let (down, ended) = tokio::join!(heartbeat, open);
    assert!(ended.is_err() && !hello.is_empty());
    assert_eq!(down["alerts"][0]["kind"], "down");
    let probe = site.call("GET", "/api/monitors/2", Value::Null, 200).await;
    assert_eq!(probe["checks"], json!([]));
}

#[tokio::test]
async fn manual_check_interrupted_by_pause_returns_conflict_without_a_sample() {
    use tokio::io::AsyncWriteExt;
    let site = Site::new(true).await;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let target = format!("http://{}/", listener.local_addr().unwrap());
    site.call(
        "POST",
        MONITORS,
        json!({"name":"web","target":target,"interval":3600}),
        201,
    )
    .await;
    let (mut first, _) = timeout(Duration::from_secs(6), listener.accept())
        .await
        .unwrap()
        .unwrap();
    first
        .write_all(b"HTTP/1.1 204 No Content\r\n\r\n")
        .await
        .unwrap();
    let before = wait_for(&site, |item| item["state"]["status"] == "up").await;
    let check = site.call("POST", "/api/monitors/1/check", Value::Null, 409);
    let interrupt = async {
        let (mut peer, _) = timeout(Duration::from_secs(6), listener.accept())
            .await
            .unwrap()
            .unwrap();
        site.call("PUT", "/api/monitors/1/pause", json!({"paused":true}), 204)
            .await;
        peer.write_all(b"HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\n\r\n")
            .await
            .unwrap();
    };
    tokio::join!(check, interrupt);
    let after = detail(&site).await;
    assert_eq!(after["state"]["status"], "paused");
    assert_eq!(after["checks"], before["checks"]);
}

#[tokio::test]
async fn tcp_probe_connects_and_test_notification_does_not_change_status() {
    let site = Site::new(true).await;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    site.call(
        "POST",
        MONITORS,
        json!({"name":"db","kind":"tcp","target":listener.local_addr().unwrap().to_string()}),
        201,
    )
    .await;
    timeout(Duration::from_secs(5), listener.accept())
        .await
        .unwrap()
        .unwrap();
    let item = wait_for(&site, |m| m["state"]["status"] == "up").await;
    assert!(item["state"]["ms"].is_number());
    let test = site
        .call("POST", "/api/monitors/1/test", Value::Null, 200)
        .await;
    assert_eq!(test["success"], true);
    assert_eq!(detail(&site).await["state"], item["state"]);
    site.call("PUT", "/api/monitors/1/pause", json!({"paused":true}), 204)
        .await;
    site.call("POST", "/api/monitors/1/check", Value::Null, 409)
        .await;
}

#[tokio::test]
async fn unrecorded_alert_reaches_external_channel_without_saving_a_message() {
    let site = Site::new(true).await;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let router = Router::new()
        .route("/check", get(|| async { StatusCode::SERVICE_UNAVAILABLE }))
        .route(
            "/alert",
            post(move |Json(body): Json<Value>| async move {
                tx.send(body).await.unwrap();
                StatusCode::NO_CONTENT
            }),
        );
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    site.call(
        "POST",
        "/api/channels",
        json!({"name":"hook","kind":"webhook","enabled":true,"secret":format!("{base}/alert")}),
        201,
    )
    .await;
    site.call("PUT", "/api/channels/2/default", Value::Null, 204)
        .await;
    site.call(
        "PUT",
        "/api/settings",
        json!({"persist":false,"share":false,"base_url":"","retention_days":0,"rpm":120}),
        200,
    )
    .await;
    site.call(
        "POST",
        MONITORS,
        json!({"name":"service","target":format!("{base}/check"),"failures":1}),
        201,
    )
    .await;
    let body = timeout(Duration::from_secs(6), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(body["title"].as_str().unwrap().contains("service"));
    assert!(body["content"].as_str().unwrap().contains("503"));
    wait_for(&site, |m| m["alerts"][0]["status"] == "success").await;
    assert_eq!(site.list().await["total"], 0);
    server.abort();
}
