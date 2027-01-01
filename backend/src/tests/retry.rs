use super::*;
use tokio::time::{Duration, timeout};

async fn team() -> (Site, String) {
    let site = Site::new(false).await;
    site.call(
        "POST",
        "/api/channels",
        json!({
            "kind":"websocket", "secret":"test-key-for-offline-desktop",
            "enabled":true, "name":"desk"
        }),
        201,
    )
    .await;
    site.call(
        "POST",
        "/api/channels",
        json!({
            "kind":"group", "name":"team", "enabled":true,
            "members":[{"id":1},{"id":2,"to":"private"}]
        }),
        201,
    )
    .await;
    let key = site
        .call("POST", "/api/channels/3/token", Value::Null, 200)
        .await["token"]
        .as_str()
        .unwrap()
        .to_owned();
    (site, key)
}

async fn send(site: &Site, key: &str) -> Value {
    let doc = dispatch::reply(site, "POST", "/push", key, json!({"content":"hello"}), 502).await;
    assert_eq!(doc["results"][0]["status"], "success");
    assert_eq!(doc["results"][1]["failure_kind"], "rejected");
    assert!(!doc.to_string().contains("private"));
    doc
}

#[tokio::test]
async fn partial_deletion_preserves_batch_failure_and_erases_the_last_summary() {
    let (site, key) = team().await;
    let doc = send(&site, &key).await;
    let status = format!("/api/message/status/{}", doc["uuid"].as_str().unwrap());
    let first = dispatch::reply(&site, "GET", &status, &key, Value::Null, 200).await;
    assert_eq!(first["status"], 3);
    site.call("DELETE", "/api/messages/2", Value::Null, 204)
        .await;
    for token in [&key[..], PUSH] {
        let result = dispatch::reply(&site, "GET", &status, token, Value::Null, 200).await;
        assert_eq!(result["status"], 3);
        assert_eq!(result["removed"], 1);
        assert_eq!(result["removed_failed"], 1);
        assert_eq!(result["results"].as_array().unwrap().len(), 1);
        assert!(!result.to_string().contains("desk"));
    }
    site.call("DELETE", "/api/messages/1", Value::Null, 204)
        .await;
    dispatch::reply(&site, "GET", &status, &key, Value::Null, 404).await;
    let db = tokio_rusqlite::rusqlite::Connection::open(site._data.path().join("push.db")).unwrap();
    let n: i64 = db
        .query_row("SELECT count(*) FROM removed_results", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn a_channel_token_only_sees_counts_for_its_own_targets() {
    let (site, _) = team().await;
    let inbox = site
        .call("POST", "/api/channels/1/token", Value::Null, 200)
        .await;
    let token = inbox["token"].as_str().unwrap();
    let doc = site
        .call(
            "POST",
            "/push",
            json!({"channel":"desk,本地收件箱","content":"test"}),
            502,
        )
        .await;
    let uuid = doc["uuid"].as_str().unwrap();
    let id = doc["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["channel"] == "desk")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    site.call("DELETE", &format!("/api/messages/{id}"), Value::Null, 204)
        .await;
    let path = format!("/api/message/status/{uuid}");
    let visible = dispatch::reply(&site, "GET", &path, token, Value::Null, 200).await;
    assert_eq!(visible["status"], 2);
    assert_eq!(visible["removed"], 0);
    assert_eq!(visible["removed_failed"], 0);
    let full = dispatch::reply(&site, "GET", &path, PUSH, Value::Null, 200).await;
    assert_eq!(full["status"], 3);
    assert_eq!(full["removed_failed"], 1);
}

#[tokio::test]
async fn concurrent_retries_enqueue_only_one_copy_of_the_failed_member() {
    let (site, key) = team().await;
    let doc = send(&site, &key).await;
    let uuid = doc["uuid"].as_str().unwrap();
    let path = format!("/api/message/{uuid}/retry");
    assert_eq!(
        site.request("POST", &path, &key, "application/json", r#"{"to":"other"}"#)
            .await
            .status(),
        400
    );
    assert_eq!(
        site.request("POST", &path, PUSH, "", "").await.status(),
        409
    );
    let (a, b) = tokio::join!(
        site.request("POST", &path, &key, "", ""),
        site.request("POST", &path, &key, "", "")
    );
    let (ok, refused) = if a.status() == 202 { (a, b) } else { (b, a) };
    assert_eq!(ok.status(), 202);
    assert_eq!(refused.status(), 409);
    let retry: Value =
        serde_json::from_slice(&to_bytes(ok.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(retry["count"], 1);
    assert_ne!(retry["uuid"], doc["uuid"]);
    assert!(!retry.to_string().contains("private"));
    let parent = dispatch::reply(
        &site,
        "GET",
        &format!("/api/message/status/{uuid}"),
        &key,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(parent["status"], 3);
    assert_eq!(parent["results"][1]["retry_uuid"], retry["uuid"]);
    let path = format!("/api/message/status/{}", retry["uuid"].as_str().unwrap());
    timeout(Duration::from_secs(3), async {
        loop {
            let report = dispatch::reply(&site, "GET", &path, &key, Value::Null, 200).await;
            if report["status"] == 3 {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let list = site.list().await;
    assert_eq!(list["total"], 3);
    assert_eq!(list["items"][0]["channel"], "desk");
    assert_eq!(list["items"][0]["to"], "private");
}

#[tokio::test]
async fn changing_a_route_or_rotating_a_key_invalidates_old_retries() {
    let (site, key) = team().await;
    let doc = send(&site, &key).await;
    let path = format!("/api/message/{}/retry", doc["uuid"].as_str().unwrap());
    site.call(
        "PUT",
        "/api/channels/3",
        json!({"name":"team","kind":"group","members":[{"id":1}],"enabled":true}),
        200,
    )
    .await;
    assert_eq!(
        site.request("POST", &path, &key, "", "").await.status(),
        409
    );
    // Rotate a key on an otherwise unchanged route, independently of the edit above.
    let (site, key) = team().await;
    let doc = send(&site, &key).await;
    let path = format!("/api/message/{}/retry", doc["uuid"].as_str().unwrap());
    let newer = site
        .call("POST", "/api/channels/3/token", Value::Null, 200)
        .await;
    assert_eq!(
        site.request("POST", &path, &key, "", "").await.status(),
        401
    );
    assert_eq!(
        site.request("POST", &path, newer["token"].as_str().unwrap(), "", "")
            .await
            .status(),
        409
    );
    assert_eq!(site.list().await["total"], 2);
}

#[tokio::test]
async fn ambiguous_or_partial_outcomes_are_filterable_and_never_replayed() {
    let dir = tempfile::tempdir().unwrap();
    let db = store::Db::open(dir.path().join("test.db")).await.unwrap();
    let hash = auth::digest(PUSH);
    db.run(move |sql| {
        sql.execute("INSERT INTO push_token VALUES(1,?)", [hash])?;
        Ok(())
    })
    .await
    .unwrap();
    for (kind, err) in [
        ("unknown", delivery::Failure::Unknown("timeout".into())),
        ("partial", delivery::Failure::Partial("part 1 sent".into())),
    ] {
        let scope = || auth::Scope::Global(auth::digest(PUSH));
        let plan = input::Input {
            content: "hello".into(),
            ..Default::default()
        }
        .normalize(false)
        .unwrap();
        let batch = db
            .reserve(scope(), plan, Arc::new(Semaphore::new(1)))
            .await
            .unwrap();
        let m = batch.jobs.into_iter().next().unwrap().message;
        db.finish(m, Some(err)).await.unwrap();
        assert!(matches!(
            db.retry(scope(), batch.uuid).await,
            Err(Error(StatusCode::CONFLICT, _))
        ));
        let page = db
            .history(store::Filter {
                status: kind.into(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].failure_kind.as_deref(), Some(kind));
    }
    assert!(db.claim().await.unwrap().is_none());
}

#[tokio::test]
async fn v1_history_remains_readable_but_cannot_be_replayed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.db");
    let uuid = uuid::Uuid::new_v4().to_string();
    {
        let db = tokio_rusqlite::rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(include_str!("../schema.sql")).unwrap();
        db.execute_batch(include_str!("../store/expand.sql"))
            .unwrap();
        db.execute("INSERT INTO push_token VALUES(1,?)", [auth::digest(PUSH)])
            .unwrap();
        db.execute(
            "INSERT INTO messages(channel_id,channel,kind,title,content,status,error,batch,owner_id)
             VALUES(1,'old','inbox','','before upgrade','failed','old error',?,1)",
            [&uuid],
        ).unwrap();
    }
    for _ in 0..2 {
        let db = store::Db::open(path.clone()).await.unwrap();
        let scope = || auth::Scope::Global(auth::digest(PUSH));
        let batch = db.status(scope(), uuid.clone()).await.unwrap();
        assert_eq!(batch.items.len(), 1);
        assert_eq!(batch.items[0].error.as_deref(), Some("old error"));
        assert_eq!(batch.items[0].failure_kind.as_deref(), Some("unknown"));
        assert!(matches!(
            db.retry(scope(), uuid.clone()).await,
            Err(Error(StatusCode::CONFLICT, _))
        ));
        assert!(db.claim().await.unwrap().is_none());
    }
}

#[tokio::test]
async fn explicit_rejection_can_recover_but_server_errors_do_not_replay() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let endpoint = Router::new().fallback(post(move |Json(doc): Json<Value>| async move {
        assert_eq!(doc["content"], "backup");
        match counter.fetch_add(1, Ordering::SeqCst) {
            0 => StatusCode::TOO_MANY_REQUESTS,
            1 => StatusCode::NO_CONTENT,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }));
    let task = tokio::spawn(async move { axum::serve(listener, endpoint).await.unwrap() });
    let site = Site::new(true).await;
    site.call(
        "POST",
        "/api/channels",
        json!({"name":"hook","kind":"webhook","enabled":true,"secret":url}),
        201,
    )
    .await;
    let data = json!({"channel":"hook","content":"backup"});
    let original = site.call("POST", "/push", data.clone(), 502).await;
    assert_eq!(original["results"][0]["failure_kind"], "rejected");
    let path = format!("/api/message/{}/retry", original["uuid"].as_str().unwrap());
    let retry = site.request("POST", &path, PUSH, "", "").await;
    assert_eq!(retry.status(), 202);
    let body: Value =
        serde_json::from_slice(&to_bytes(retry.into_body(), 4096).await.unwrap()).unwrap();
    let status = format!("/api/message/status/{}", body["uuid"].as_str().unwrap());
    timeout(Duration::from_secs(3), async {
        loop {
            let batch = dispatch::reply(&site, "GET", &status, PUSH, Value::Null, 200).await;
            if batch["status"] == 2 {
                break;
            }
            assert_ne!(batch["status"], 3);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let ambiguous = site.call("POST", "/push", data, 502).await;
    assert_eq!(ambiguous["results"][0]["failure_kind"], "unknown");
    let path = format!("/api/message/{}/retry", ambiguous["uuid"].as_str().unwrap());
    assert_eq!(
        site.request("POST", &path, PUSH, "", "").await.status(),
        409
    );
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    task.abort();
}

#[tokio::test]
async fn administrator_retries_selected_recipients_without_replaying_successful_items() {
    let (site, key) = team().await;
    let group = json!({"kind":"group","name":"team","enabled":true,
        "members":[{"id":1},{"id":2,"to":"desk-a"},{"id":2,"to":"desk-b"}]});
    site.call("PUT", "/api/channels/3", group.clone(), 200)
        .await;
    let original = site
        .call(
            "POST",
            "/api/send",
            json!({"channel":"team","content":"private"}),
            502,
        )
        .await;
    let uuid = original["uuid"].as_str().unwrap();
    let path = format!("/api/batches/{uuid}");
    let retry = format!("{path}/retry");
    assert_eq!(site.request("GET", &path, &key, "", "").await.status(), 401);
    assert_eq!(
        site.request("POST", &retry, &key, "application/json", r#"{"ids":[2]}"#)
            .await
            .status(),
        401
    );
    let detail = site.call("GET", &path, Value::Null, 200).await;
    assert_eq!(detail["retryable_ids"], json!([2, 3]));
    assert_eq!(detail["items"][1]["to"], "desk-a");
    assert!(
        detail["items"][1]["diagnostic"]["retry_recommended"]
            .as_bool()
            .unwrap()
    );
    for item in detail["items"].as_array().unwrap() {
        assert!(item["duration_ms"].is_u64());
        assert!(item["completed_at"].is_u64());
        assert!(item.get("route_guard").is_none());
    }
    for ids in [json!([]), json!([2, 2]), json!([-1])] {
        site.call("POST", &retry, json!({"ids":ids}), 400).await;
    }
    site.call("POST", &retry, json!({"ids":[1,2]}), 409).await;
    site.call("POST", &retry, json!({"ids":[2,10]}), 409).await;
    assert_eq!(
        site.request(
            "POST",
            &retry,
            "session",
            "application/json",
            r#"{"ids":[2],"to":"external"}"#
        )
        .await
        .status(),
        422
    );
    assert_eq!(site.list().await["total"], 3);
    let r = site.call("POST", &retry, json!({"ids":[3]}), 202).await;
    assert_eq!(r["count"], 1);
    let child = site
        .call(
            "GET",
            &format!("/api/batches/{}", r["uuid"].as_str().unwrap()),
            Value::Null,
            200,
        )
        .await;
    assert_eq!(child["items"][0]["retry_of"], original["uuid"]);
    assert_eq!(child["items"][0]["to"], "desk-b");
    assert_eq!(child["items"].as_array().unwrap().len(), 1);
    let detail = site.call("GET", &path, Value::Null, 200).await;
    assert_eq!(detail["retryable_ids"], json!([2]));
    assert_eq!(detail["items"][2]["retry_uuid"], r["uuid"]);
    site.call("POST", &retry, json!({"ids":[3]}), 409).await;
    timeout(Duration::from_secs(3), async {
        while site.list().await["items"][0]["status"] != "failed" {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let mut changed = group;
    changed["members"][1]["to"] = json!("someone-new");
    site.call("PUT", "/api/channels/3", changed, 200).await;
    assert_eq!(
        site.call("GET", &path, Value::Null, 200).await["retryable_ids"],
        json!([])
    );
    site.call("POST", &retry, json!({"ids":[2]}), 409).await;
    assert_eq!(site.list().await["total"], 4);
}

#[tokio::test]
async fn admin_and_issuer_share_one_atomic_retry_claim() {
    let (site, key) = team().await;
    let doc = send(&site, &key).await;
    let uuid = doc["uuid"].as_str().unwrap();
    let admin = format!("/api/batches/{uuid}/retry");
    let issuer = format!("/api/message/{uuid}/retry");
    let (a, b) = tokio::join!(
        site.request(
            "POST",
            &admin,
            "session",
            "application/json",
            r#"{"ids":[2]}"#
        ),
        site.request("POST", &issuer, &key, "", "")
    );
    let mut codes = [a.status().as_u16(), b.status().as_u16()];
    codes.sort();
    assert_eq!(codes, [202, 409]);
    let rows = site.list().await;
    assert_eq!(rows["total"], 3);
    assert_eq!(rows["items"][0]["retry_of"], doc["uuid"]);
    assert_eq!(rows["items"][0]["to"], "private");
}

#[tokio::test]
async fn admin_cannot_retry_a_legacy_failure_without_a_route_guard() {
    let (site, key) = team().await;
    let doc = send(&site, &key).await;
    let uuid = doc["uuid"].as_str().unwrap();
    let db = tokio_rusqlite::rusqlite::Connection::open(site._data.path().join("push.db")).unwrap();
    db.execute("UPDATE messages SET route_guard=NULL", [])
        .unwrap();
    site.call(
        "POST",
        &format!("/api/batches/{uuid}/retry"),
        json!({"ids":[2]}),
        409,
    )
    .await;
    assert_eq!(
        site.request("POST", &format!("/api/message/{uuid}/retry"), &key, "", "")
            .await
            .status(),
        202
    );
}
