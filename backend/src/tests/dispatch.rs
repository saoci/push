use super::*;

pub(super) async fn reply(
    site: &Site,
    method: &str,
    path: &str,
    key: &str,
    body: Value,
    expected: u16,
) -> Value {
    let resp = site
        .request(method, path, key, "application/json", &body.to_string())
        .await;
    let status = resp.status();
    let buf = to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    assert_eq!(status, expected, "{}", String::from_utf8_lossy(&buf));
    serde_json::from_slice(&buf).unwrap()
}

#[tokio::test]
async fn group_token_cannot_escape_group_and_is_revocable() {
    let site = Site::new(false).await;
    site.call(
        "POST",
        "/api/channels",
        json!({"kind":"group","name":"只归档","members":[{"id":1}],"enabled":true}),
        201,
    )
    .await;
    let first = site
        .call("POST", "/api/channels/2/token", Value::Null, 200)
        .await;
    let key = first["token"].as_str().unwrap();
    let msg = reply(&site, "POST", "/push", key, json!({"content":"ok"}), 200).await;
    assert_eq!(msg["results"][0]["channel_id"], 1);
    let path = format!("/api/message/status/{}", msg["uuid"].as_str().unwrap());
    assert_eq!(
        reply(&site, "GET", &path, key, Value::Null, 200).await["status"],
        2
    );
    reply(&site, "GET", &path, "", Value::Null, 401).await;
    for channel in ["本地收件箱", "只归档,本地收件箱", "unknown"] {
        reply(
            &site,
            "POST",
            "/push",
            key,
            json!({"content":"fail","channel":channel}),
            401,
        )
        .await;
    }
    let own = site
        .call("POST", "/api/channels/1/token", Value::Null, 200)
        .await;
    reply(
        &site,
        "GET",
        &path,
        own["token"].as_str().unwrap(),
        Value::Null,
        404,
    )
    .await;
    let second = site
        .call("POST", "/api/channels/2/token", Value::Null, 200)
        .await;
    reply(&site, "GET", &path, key, Value::Null, 401).await;
    site.call("DELETE", "/api/channels/2/token", Value::Null, 204)
        .await;
    reply(
        &site,
        "GET",
        &path,
        second["token"].as_str().unwrap(),
        Value::Null,
        401,
    )
    .await;
    let same = site
        .call(
            "POST",
            "/push",
            json!({"channel":"只归档,本地收件箱","content":"dedup"}),
            200,
        )
        .await;
    assert_eq!(same["results"].as_array().unwrap().len(), 1);
    assert_eq!(site.list().await["total"], 2);
}

#[tokio::test]
async fn api_accepts_queue_and_reports_completion() {
    let site = Site::new(false).await;
    let msg = site
        .call(
            "POST",
            "/push",
            json!({"title":"代码","content":"a < b","async":true,"render_mode":"code"}),
            202,
        )
        .await;
    assert_eq!(msg["results"][0]["status"], "queued");
    let path = format!("/api/message/status/{}", msg["uuid"].as_str().unwrap());
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let report = reply(&site, "GET", &path, PUSH, Value::Null, 200).await;
            if report["status"] == 2 {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(site.list().await["items"][0]["render_mode"], "code");
    let compat = reply(
        &site,
        "POST",
        "/push/admin",
        "",
        json!({"short":"摘要","desp":"**内容**","token":PUSH}),
        200,
    )
    .await;
    assert_eq!(compat["results"][0]["description"], "摘要");
    assert_eq!(compat["results"][0]["render_mode"], "markdown");
    let path = format!("/{PUSH}.send?title=OnlyTitle");
    assert_eq!(
        reply(&site, "GET", &path, "", Value::Null, 200).await["code"],
        0
    );
    assert_eq!(
        site.request("GET", &format!("/push?token={PUSH}&content=x"), "", "", "")
            .await
            .status(),
        401
    );
}

#[tokio::test]
async fn restart_resumes_only_unclaimed_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("queue.db");
    {
        let db = store::Db::open(path.clone()).await.unwrap();
        for body in ["claimed", "waiting"] {
            let plan = input::Input {
                content: body.into(),
                asynchronous: true,
                ..Default::default()
            }
            .normalize(false)
            .unwrap();
            db.reserve(auth::Scope::All, plan, Arc::new(Semaphore::new(1)))
                .await
                .unwrap();
        }
        assert_eq!(
            db.claim().await.unwrap().unwrap().message.content,
            "claimed"
        );
    }
    let db = store::Db::open(path).await.unwrap();
    let page = db.history(Default::default()).await.unwrap();
    assert_eq!(page.items[1].status, "failed");
    assert_eq!(page.items[1].failure_kind.as_deref(), Some("unknown"));
    assert_eq!(page.items[0].status, "queued");
    let (first, second) = tokio::join!(db.claim(), db.claim());
    let jobs = [first.unwrap(), second.unwrap()];
    assert_eq!(jobs.iter().flatten().count(), 1);
    assert_eq!(
        jobs.iter().flatten().next().unwrap().message.content,
        "waiting"
    );
    assert!(db.claim().await.unwrap().is_none());
}

#[tokio::test]
async fn rate_limit_does_not_block_console_and_nonpersistent_mode_is_explicit() {
    let site = Site::new(false).await;
    site.call("POST","/api/channels",json!({"name":"external","kind":"websocket","secret":"test-external-websocket-key","enabled":true}),201).await;
    site.call("PUT", "/api/channels/2/default", Value::Null, 204)
        .await;
    site.call(
        "PUT",
        "/api/settings",
        json!({"persist":false,"share":false,"base_url":"","retention_days":0,"rpm":2}),
        200,
    )
    .await;
    site.call(
        "POST",
        "/push",
        json!({"content":"no inbox","channel":"本地收件箱"}),
        400,
    )
    .await;
    site.call(
        "POST",
        "/push",
        json!({"content":"no queue","async":true}),
        400,
    )
    .await;
    site.call("POST", "/push", json!({"content":"slow down"}), 429)
        .await;
    assert_eq!(site.list().await["total"], 0);
}

#[tokio::test]
async fn push_retains_desp_alongside_content_and_accepts_form_aliases() {
    let site = Site::new(false).await;
    let msg = site
        .call(
            "POST",
            "/push",
            json!({"desp":"before","content":"after"}),
            200,
        )
        .await;
    assert_eq!(msg["results"][0]["description"], "before");
    assert_eq!(msg["results"][0]["content"], "after");
    let path = format!("/push/admin?token={PUSH}");
    let response = site
        .request(
            "POST",
            &path,
            "",
            "application/x-www-form-urlencoded",
            "short=summary&desp=a%2Bb&render_mode=raw",
        )
        .await;
    assert_eq!(response.status(), 200);
    let items = site.list().await;
    assert_eq!(items["items"][0]["content"], "a+b");
    assert_eq!(items["items"][0]["description"], "summary");
    assert_eq!(items["items"][0]["render_mode"], "raw");
}

#[tokio::test]
async fn default_group_cannot_be_broken_by_disabling_an_indirect_target() {
    let site = Site::new(false).await;
    for name in ["first", "second"] {
        site.call("POST", "/api/channels",
            json!({"kind":"webhook","name":name,"enabled":true,"secret":"https://example.org/hook"}),
            201).await;
    }
    site.call(
        "POST",
        "/api/channels",
        json!({"kind":"group","name":"oncall","enabled":true,"members":[{"id":2}]}),
        201,
    )
    .await;
    site.call("PUT", "/api/channels/4/default", Value::Null, 204)
        .await;
    site.call(
        "PUT",
        "/api/channels/2",
        json!({"kind":"webhook","name":"first","enabled":false}),
        400,
    )
    .await;
    site.call(
        "PUT",
        "/api/channels/3",
        json!({"kind":"webhook","name":"second","enabled":false}),
        200,
    )
    .await;
    site.call(
        "PUT",
        "/api/channels/4",
        json!({"kind":"group","name":"oncall","enabled":true,"members":[{"id":3}]}),
        400,
    )
    .await;
    let items = site.call("GET", "/api/channels", Value::Null, 200).await;
    assert_eq!(items[1]["enabled"], true);
    assert_eq!(items[3]["members"][0]["id"], 2);
}

#[tokio::test]
async fn switching_to_anonymous_smtp_needs_explicit_password_removal_and_loopback() {
    let site = Site::new(true).await;
    let mut cfg = json!({"kind":"smtp","name":"mail","enabled":true,"target":"a@example.com",
        "secret":"password","config":{"from":"b@example.com","username":"tester",
        "port":465,"server":"smtp.example.com","tls":"tls"}});
    site.call("POST", "/api/channels", cfg.clone(), 201).await;
    cfg["config"] = json!({"from":"b@example.com","port":25,"server":"127.0.0.1","tls":"plain"});
    cfg["secret"] = json!("");
    site.call("PUT", "/api/channels/2", cfg.clone(), 400).await;
    cfg["clear_secret"] = json!(true);
    site.call("PUT", "/api/channels/2", cfg.clone(), 200).await;
    cfg["config"]["server"] = json!("smtp.example.com");
    site.call("PUT", "/api/channels/2", cfg, 400).await;
}

#[tokio::test]
async fn scoped_key_can_neither_override_nor_read_group_recipients() {
    let site = Site::new(false).await;
    let channel = json!({
        "kind":"websocket","name":"local","enabled":true,
        "secret":"example-only-offline-socket-secret"
    });
    site.call("POST", "/api/channels", channel, 201).await;
    let group = json!({
        "kind":"group","name":"team","enabled":true,
        "members":[{"id":2,"to":"private-user"}]
    });
    site.call("POST", "/api/channels", group, 201).await;
    let token = site
        .call("POST", "/api/channels/3/token", Value::Null, 200)
        .await;
    let key = token["token"].as_str().unwrap();
    for field in ["to", "openid"] {
        reply(
            &site,
            "POST",
            "/push",
            key,
            json!({"content":"no",field:"other"}),
            403,
        )
        .await;
    }
    assert_eq!(site.list().await["total"], 0);
    let msg = reply(&site, "POST", "/push", key, json!({"content":"ok"}), 502).await;
    assert!(!msg.to_string().contains("private-user"));
    let msg = reply(
        &site,
        "POST",
        "/push",
        key,
        json!({"content":"ok","async":true}),
        202,
    )
    .await;
    assert!(!msg.to_string().contains("private-user"));
    assert_eq!(site.list().await["items"][0]["to"], "private-user");
}

#[tokio::test]
async fn legacy_json_tolerates_extra_and_null_fields_without_relaxing_push() {
    let site = Site::new(false).await;
    let data = json!({"title":"备份完成","url":null,"extra":true});
    let doc = site.call("POST", "/push/admin", data, 200).await;
    assert_eq!(doc["results"][0]["content"], "备份完成");
    for data in [
        json!({"content":"ok","url":null}),
        json!({"content":"ok","extra":true}),
    ] {
        site.call("POST", "/push", data, 400).await;
    }
    site.call("POST", "/push/admin", json!({"content":42}), 400)
        .await;
    site.call(
        "POST",
        "/push/admin",
        json!({"content":"ok","url":"file:///test"}),
        400,
    )
    .await;
}

#[tokio::test]
async fn nonpersistent_mode_always_has_a_usable_default() {
    let site = Site::new(false).await;
    let mut cfg = site.call("GET", "/api/settings", Value::Null, 200).await;
    cfg["persist"] = json!(false);
    site.call("PUT", "/api/settings", cfg.clone(), 400).await;
    site.call("POST","/api/channels",json!({"kind":"websocket","secret":"a-very-long-test-socket-key","name":"desktop","enabled":true}),201).await;
    let mut group =
        json!({"kind":"group","name":"team","members":[{"id":1},{"id":2}],"enabled":true});
    site.call("POST", "/api/channels", group.clone(), 201).await;
    site.call("PUT", "/api/channels/3/default", Value::Null, 204)
        .await;
    site.call("PUT", "/api/settings", cfg.clone(), 400).await;
    assert_eq!(
        site.call("GET", "/api/settings", Value::Null, 200).await["persist"],
        true
    );
    site.call("PUT", "/api/channels/2/default", Value::Null, 204)
        .await;
    site.call("PUT", "/api/settings", cfg, 200).await;
    for id in [1, 3] {
        site.call(
            "PUT",
            &format!("/api/channels/{id}/default"),
            Value::Null,
            400,
        )
        .await;
    }
    group["members"] = json!([{"id":2}]);
    site.call("PUT", "/api/channels/3", group.clone(), 200)
        .await;
    site.call("PUT", "/api/channels/3/default", Value::Null, 204)
        .await;
    group["members"] = json!([{"id":1}]);
    site.call("PUT", "/api/channels/3", group, 400).await;
    let report = site
        .call("POST", "/push", json!({"content":"test"}), 502)
        .await;
    assert_eq!(report["results"][0]["channel"], "desktop");
    assert_eq!(site.list().await["total"], 0);
}
