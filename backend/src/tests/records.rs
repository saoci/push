use super::*;

#[tokio::test]
async fn links_are_private_by_default_and_revocation_is_permanent() {
    let site = Site::new(false).await;
    let text = json!({"content":"**报告**<img src=x onerror=alert(1)>","render_mode":"markdown"});
    let first = site.call("POST", "/push", text.clone(), 200).await;
    assert!(first["results"][0]["share_url"].is_null());
    let mut cfg = site.call("GET", "/api/settings", Value::Null, 200).await;
    cfg["share"] = json!(true);
    cfg["base_url"] = json!("https://push.example.org/");
    site.call("PUT", "/api/settings", cfg.clone(), 200).await;
    let msg = site.call("POST", "/push", text, 200).await;
    let path = msg["results"][0]["share_url"]
        .as_str()
        .unwrap()
        .strip_prefix("https://push.example.org")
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
    let dir = tempfile::tempdir().unwrap();
    let db = store::Db::open(dir.path().join("test.db")).await.unwrap();
    db.run(|db| {
        for (status, queued, days) in [
            ("success", false, 40), ("failed", false, 35), ("success", false, 1),
            ("pending", false, 50), ("pending", true, 45),
        ] {
            db.execute(
                "INSERT INTO messages(channel_id,channel,kind,title,content,created_at,status,queued)
                 VALUES(1,'inbox','inbox','example','test',unixepoch()-?1*86400,?2,?3)",
                (days,status,queued)
            )?;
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
