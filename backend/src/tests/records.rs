use super::*;

#[tokio::test]
async fn links_are_private_by_default_and_revocation_is_permanent() {
    let site = Site::new(false).await;
    let text = json!({"content":"**报告**<img src=x onerror=alert(1)>","render_mode":"markdown"});
    let first = site.call("POST", "/push", text.clone(), 200).await;
    assert!(first["results"][0]["share_url"].is_null());
    let mut cfg = site.call("GET", "/api/settings", Value::Null, 200).await;
    cfg["share"] = json!(true);
    cfg["base_url"] = json!("https://gateway.example.org/");
    site.call("PUT", "/api/settings", cfg.clone(), 200).await;
    let msg = site.call("POST", "/push", text, 200).await;
    let path = msg["results"][0]["share_url"]
        .as_str()
        .unwrap()
        .strip_prefix("https://gateway.example.org")
        .unwrap();
    let resp = site.request("GET", path, "", "", "").await;
    assert_eq!(resp.status(), 200);
    let bytes = to_bytes(resp.into_body(), 32768).await.unwrap();
    let html = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(html.contains("<strong>报告</strong>") && !html.contains("<img"));
    for share in [false, true] {
        cfg["share"] = json!(share);
        site.call("PUT", "/api/settings", cfg.clone(), 200).await;
        assert_eq!(site.request("GET", path, "", "", "").await.status(), 404);
    }
    site.call("DELETE", "/api/messages/1", Value::Null, 204)
        .await;
    assert_eq!(site.list().await["total"], 1);
    site.call("DELETE", "/api/messages?confirm=no", Value::Null, 400)
        .await;
    let cleared = site
        .call("DELETE", "/api/messages?confirm=delete", Value::Null, 200)
        .await;
    assert_eq!(cleared["deleted"], 1);
    assert_eq!(site.list().await["total"], 0);
}

#[tokio::test]
async fn stream_requires_an_active_session_and_never_carries_content() {
    use axum::body::HttpBody;
    let site = Site::new(false).await;
    let path = "/api/message/stream";
    assert_eq!(
        site.request("GET", path, "cookie", "", "").await.status(),
        401
    );
    let response = site.request("GET", path, "session", "", "").await;
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/event-stream"
    );
    let mut body = response.into_body();
    let first = futures_util::future::poll_fn(|cx| std::pin::Pin::new(&mut body).poll_frame(cx))
        .await
        .unwrap()
        .unwrap();
    assert!(first.data_ref().unwrap().starts_with(b"data:"));
    site.call("POST", "/push", json!({"content":"private"}), 200)
        .await;
    let next = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        futures_util::future::poll_fn(|cx| std::pin::Pin::new(&mut body).poll_frame(cx)),
    )
    .await
    .unwrap()
    .unwrap()
    .unwrap();
    let message = std::str::from_utf8(next.data_ref().unwrap()).unwrap();
    assert!(message.starts_with("data:") && !message.contains("private"));
}

#[tokio::test]
async fn retention_and_manual_cleanup_keep_queued_and_active_rows() {
    let db = store::Db::test().await;
    db.run(async |db| {
        for (status, queued, days) in [
            ("success", false, 40), ("failed", false, 35), ("success", false, 1),
            ("pending", false, 50), ("pending", true, 45),
        ] {
            db.execute(
                "INSERT INTO messages(channel_id,channel,kind,title,content,created_at,status,queued)
                 VALUES(1,'inbox','inbox','example','test',$1,$2,$3)",
                &[&(store::now() - days * 86400i64), &status,&queued]
            ).await?;
        }
        Ok(())
    }).await.unwrap();
    assert_eq!(db.prune().await.unwrap(), 0);
    let mut cfg = db.settings().await.unwrap();
    cfg.retention_days = 37;
    db.configure(cfg).await.unwrap();
    assert_eq!(db.prune().await.unwrap(), 1);
    assert_eq!(db.delete_messages(None, 30).await.unwrap(), 1);
    assert_eq!(db.delete_messages(Some(4), 0).await.unwrap(), 0);
    assert_eq!(db.delete_messages(None, 0).await.unwrap(), 1);
    let history = db.history(Default::default()).await.unwrap();
    assert_eq!(history.total, 2);
    assert_eq!(history.items[0].status, "queued");
    assert_eq!(history.items[1].status, "pending");
}

#[tokio::test]
async fn share_deadlines_rotations_and_revocation_apply_to_one_message_only() {
    let site = Site::new(false).await;
    let base = "https://gateway.example.org";
    let route = "/api/messages/1/share";
    site.call("POST", "/push", json!({"content":"first"}), 200)
        .await;
    site.call("PUT", route, json!({"hours":1}), 400).await;
    let mut cfg = site.call("GET", "/api/settings", Value::Null, 200).await;
    cfg["share"] = json!(true);
    cfg["base_url"] = json!(base);
    cfg["share_hours"] = json!(2);
    site.call("PUT", "/api/settings", cfg.clone(), 200).await;
    let other = site
        .call("POST", "/push", json!({"content":"second"}), 200)
        .await;
    let second = &other["results"][0];
    assert_eq!(
        second["share_expires_at"].as_i64().unwrap() - second["created_at"].as_i64().unwrap(),
        7200
    );
    let other_url = second["share_url"]
        .as_str()
        .unwrap()
        .strip_prefix(base)
        .unwrap();
    assert_eq!(
        site.request("PUT", route, PUSH, "application/json", r#"{"hours":2}"#)
            .await
            .status(),
        401
    );
    site.call("PUT", route, json!({"hours":87601}), 400).await;
    let one = site.call("PUT", route, json!({"hours":1}), 200).await;
    let one = one["share_url"]
        .as_str()
        .unwrap()
        .strip_prefix(base)
        .unwrap();
    assert_eq!(site.request("GET", one, "", "", "").await.status(), 200);
    let two = site.call("PUT", route, json!({"hours":2}), 200).await;
    let two = two["share_url"]
        .as_str()
        .unwrap()
        .strip_prefix(base)
        .unwrap();
    assert_ne!(one, two);
    assert_eq!(site.request("GET", one, "", "", "").await.status(), 404);
    assert_eq!(site.request("GET", two, "", "", "").await.status(), 200);
    site.db
        .run(async |db| {
            db.execute(
                "UPDATE messages SET share_expires_at=$1 WHERE id=1",
                &[&store::now()],
            )
            .await?;
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(site.request("GET", two, "", "", "").await.status(), 404);
    assert!(site.list().await["items"][1]["share_url"].is_null());
    let permanent = site.call("PUT", route, json!({"hours":0}), 200).await;
    assert!(permanent["share_expires_at"].is_null());
    let link = permanent["share_url"]
        .as_str()
        .unwrap()
        .strip_prefix(base)
        .unwrap();
    assert_eq!(site.request("GET", link, "", "", "").await.status(), 200);
    site.call("DELETE", route, Value::Null, 204).await;
    assert_eq!(site.request("GET", link, "", "", "").await.status(), 404);
    assert_eq!(
        site.request("GET", other_url, "", "", "").await.status(),
        200
    );
    cfg["share_hours"] = json!(999999);
    site.call("PUT", "/api/settings", cfg, 400).await;
}

#[tokio::test]
async fn batch_filters_match_one_recipient_but_report_all_outcomes_and_removed_counts() {
    let site = Site::new(false).await;
    site.call("POST","/api/channels",json!({"kind":"websocket","name":"offline","enabled":true,"secret":"test-key-for-offline-desktop"}),201).await;
    site.call(
        "POST",
        "/api/channels",
        json!({"kind":"group","name":"team","enabled":true,
        "members":[{"id":1},{"id":2,"to":"ops-a"},{"id":2,"to":"ops-b"}]}),
        201,
    )
    .await;
    for i in 0..2 {
        site.call(
            "POST",
            "/push",
            json!({"channel":"team","title":format!("deploy {i}"),"content":"status"}),
            502,
        )
        .await;
    }
    let list = site
        .call(
            "GET",
            "/api/messages?grouped=true&status=success&limit=1&page=2",
            Value::Null,
            200,
        )
        .await;
    assert_eq!(list["total"], 2);
    let first = &list["items"][0];
    assert_eq!(first["title"], "deploy 0");
    let batch = first["uuid"].as_str().unwrap();
    let at = first["created_at"].as_i64().unwrap();
    assert_eq!(
        list["batches"][batch],
        json!({"total":3,"success":1,"failed":2,"removed":0})
    );
    let delivered=site.call("GET",&format!("/api/messages?status=rejected&channel_id=3&batch={batch}&recipient=ops-b&from={at}&until={}&q=deploy",at+1),Value::Null,200).await;
    assert_eq!(delivered["total"], 1);
    assert_eq!(delivered["items"][0]["to"], "ops-b");
    for (filter, expected) in [
        (format!("until={at}"), 0),
        ("channel_id=2".into(), 4),
        ("recipient=ops".into(), 4),
        ("error=nonexistent".into(), 0),
        ("recipient=%25".into(), 0),
        ("q=%27%20OR%201%3D1".into(), 0),
    ] {
        let page = site
            .call("GET", &format!("/api/messages?{filter}"), Value::Null, 200)
            .await;
        assert_eq!(page["total"], expected);
    }
    site.call("GET", "/api/messages?from=33&until=33", Value::Null, 400)
        .await;
    site.call("DELETE", "/api/messages/2", Value::Null, 204)
        .await;
    let updated = site
        .call(
            "GET",
            "/api/messages?grouped=true&channel_id=1",
            Value::Null,
            200,
        )
        .await;
    assert_eq!(
        updated["batches"][batch],
        json!({"total":3,"success":1,"failed":2,"removed":1})
    );
}

#[tokio::test]
async fn statistics_use_completion_timings_and_rank_sanitized_failure_reasons() {
    let site = Site::new(false).await;
    site.db
        .run(async |db| {
            db.batch_execute(
                "INSERT INTO messages(channel_id,channel,kind,title,content,created_at,
                    status,error,failure_kind,duration_ms) VALUES
                 (1,'inbox','inbox','','a',1,'success',NULL,NULL,NULL),
                 (2,'old','websocket','','b',2,'failed','offline','rejected',2),
                 (2,'new','websocket','','c',3,'failed','offline','rejected',5),
                 (2,'new','websocket','','d',4,'failed','timeout','unknown',8),
                 (2,'new','websocket','','e',5,'pending',NULL,NULL,NULL),
                 (1,'inbox','inbox','','outside',6,'success',NULL,NULL,100)",
            )
            .await?;
            Ok(())
        })
        .await
        .unwrap();
    let url = "/api/stats/channels?from=1&until=6";
    assert_eq!(site.request("GET", url, PUSH, "", "").await.status(), 401);
    let stats = site.call("GET", url, Value::Null, 200).await;
    assert_eq!(
        stats["channels"][0],
        json!({"channel_id":2,"kind":"websocket","channel":"new","total":4,
        "success":0,"failed":3,"timed":3,"average_ms":5.0})
    );
    assert!(stats["channels"][1]["average_ms"].is_null());
    assert_eq!(stats["channels"][1]["total"], 1);
    assert_eq!(
        stats["failures"][0],
        json!({"failure_kind":"rejected","error":"offline","count":2})
    );
    assert_eq!(
        site.call("GET", "/api/messages?error=offline", Value::Null, 200)
            .await["total"],
        2
    );
    for url in [
        "/api/stats/channels?from=0&until=99999999",
        "/api/stats/channels?from=4&until=2",
    ] {
        site.call("GET", url, Value::Null, 400).await;
    }
}

#[tokio::test]
async fn a_rotated_share_is_not_returned_to_an_in_flight_sender() {
    let db = store::Db::test().await;
    let mut cfg = db.settings().await.unwrap();
    cfg.share = true;
    cfg.base_url = "https://gateway.example.org".into();
    db.configure(cfg).await.unwrap();
    let plan = input::Input {
        content: "work".into(),
        ..Default::default()
    }
    .normalize(false)
    .unwrap();
    let mut batch = db
        .reserve(auth::Scope::All, plan, Arc::new(Semaphore::new(1)))
        .await
        .unwrap();
    let pending = batch.jobs.pop().unwrap().message;
    let id = pending.id;
    let rotated = db.share(id, Some(1)).await.unwrap();
    assert!(pending.share_url.is_some() && rotated.share_url.is_some());
    assert_ne!(pending.share_url, rotated.share_url);
    let finished = db.finish(pending, None).await.unwrap();
    assert!(finished.share_url.is_none() && finished.share_expires_at.is_none());
    assert_eq!(db.detail(id).await.unwrap().share_url, rotated.share_url);
}

#[tokio::test]
async fn legacy_settings_updates_preserve_existing_expiry_limits() {
    let site = Site::new(false).await;
    let mut cfg = site.call("GET", "/api/settings", Value::Null, 200).await;
    cfg["share"] = json!(true);
    cfg["base_url"] = json!("https://gateway.example.org");
    cfg["share_hours"] = json!(6);
    cfg["idempotency_hours"] = json!(12);
    site.call("PUT", "/api/settings", cfg.clone(), 200).await;
    let legacy = cfg.as_object_mut().unwrap();
    legacy.remove("share_hours");
    legacy.remove("idempotency_hours");
    cfg["rpm"] = json!(70);
    let saved = site.call("PUT", "/api/settings", cfg, 200).await;
    assert_eq!(saved["rpm"], 70);
    assert_eq!(saved["share_hours"], 6);
    assert_eq!(saved["idempotency_hours"], 12);
    let sent = site
        .call("POST", "/push", json!({"content":"private"}), 200)
        .await;
    let item = &sent["results"][0];
    assert_eq!(
        item["share_expires_at"].as_i64().unwrap() - item["created_at"].as_i64().unwrap(),
        21600
    );
}

#[tokio::test]
async fn a_queued_share_can_be_revoked_but_not_replaced_before_claim() {
    let db = store::Db::test().await;
    let mut cfg = db.settings().await.unwrap();
    cfg.share = true;
    cfg.base_url = "https://gateway.example.org".into();
    db.configure(cfg).await.unwrap();
    let plan = input::Input {
        content: "queued".into(),
        asynchronous: true,
        ..Default::default()
    }
    .normalize(false)
    .unwrap();
    let batch = db
        .reserve(auth::Scope::All, plan, Arc::new(Semaphore::new(1)))
        .await
        .unwrap();
    let queued = &batch.jobs[0].message;
    assert!(queued.share_url.is_some());
    let id = queued.id;
    assert!(matches!(
        db.share(id, Some(1)).await,
        Err(Error(StatusCode::CONFLICT, _))
    ));
    assert_eq!(db.detail(id).await.unwrap().share_url, queued.share_url);
    assert!(db.share(id, None).await.unwrap().share_url.is_none());
    assert!(matches!(
        db.share(id, Some(1)).await,
        Err(Error(StatusCode::CONFLICT, _))
    ));
    let job = db.claim().await.unwrap().unwrap();
    assert!(job.message.share_url.is_none());
    assert!(db.share(id, Some(1)).await.unwrap().share_url.is_some());
    assert!(
        db.finish(job.message, None)
            .await
            .unwrap()
            .share_url
            .is_none()
    );
}

#[tokio::test]
async fn history_rejects_null_bytes_in_text_filters() {
    let site = Site::new(false).await;
    for key in ["q", "batch", "recipient", "error"] {
        site.call(
            "GET",
            &format!("/api/messages?{key}=a%00b"),
            Value::Null,
            400,
        )
        .await;
    }
}
