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
    let db = store::Db::test().await;
    {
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
    let db = db.reopen().await;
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

#[tokio::test]
async fn legacy_inputs_respect_case_aliases_and_refuse_ambiguous_destinations() {
    let site = Site::new(false).await;
    site.call(
        "POST",
        "/api/channels",
        json!({
            "name":"desk","kind":"websocket","secret":"test-offline-client-secret","enabled":true
        }),
        201,
    )
    .await;
    let data = json!({"content":"notice","Channel":"desk","OpenId":"tester","unused":1});
    let doc = site.call("POST", "/push/admin", data.clone(), 502).await;
    assert_eq!(doc["results"][0]["channel"], "desk");
    assert_eq!(doc["results"][0]["to"], "tester");
    assert_eq!(doc["queryable"], true);
    assert_eq!(doc["persisted"], true);
    site.call("POST", "/push", data, 400).await;
    for bad in [
        r#"{"content":"x","Channel":"desk","channel":"wrong"}"#,
        r#"{"content":"x","channel":"desk","channel":"wrong"}"#,
        r#"{"content":"x","To":"x","openid":"y"}"#,
    ] {
        assert_eq!(
            site.request("POST", "/push/admin", PUSH, "application/json", bad)
                .await
                .status(),
            400
        );
    }
    for (method, path, mime, body) in [
        ("GET", "/push/admin?Content=x&Channel=desk&extra=1", "", ""),
        (
            "POST",
            "/push/admin",
            "application/x-www-form-urlencoded",
            "Content=x&Channel=desk&extra=1",
        ),
        (
            "POST",
            "/push/admin",
            "multipart/form-data; boundary=b",
            "--b\r\nContent-Disposition: form-data; name=\"Content\"\r\n\r\nx\r\n--b\r\nContent-Disposition: form-data; name=\"Channel\"\r\n\r\ndesk\r\n--b--\r\n",
        ),
    ] {
        let resp = site.request(method, path, PUSH, mime, body).await;
        assert_eq!(resp.status(), 502);
        let msg: Value =
            serde_json::from_slice(&to_bytes(resp.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(msg["results"][0]["channel"], "desk");
    }
    assert_eq!(site.list().await["total"], 4);
}

#[tokio::test]
async fn unavailable_status_is_explicit_in_both_push_apis() {
    let site = Site::new(false).await;
    site.call(
        "POST",
        "/api/channels",
        json!({
            "name":"desk","kind":"websocket","secret":"test-offline-client-secret","enabled":true
        }),
        201,
    )
    .await;
    site.call("PUT", "/api/channels/2/default", Value::Null, 204)
        .await;
    let mut cfg = site.call("GET", "/api/settings", Value::Null, 200).await;
    cfg["persist"] = json!(false);
    site.call("PUT", "/api/settings", cfg, 200).await;
    for path in ["/push", "/push/admin"] {
        let report = site.call("POST", path, json!({"content":"x"}), 502).await;
        assert_eq!(report["persisted"], false);
        assert_eq!(report["queryable"], false);
        assert!(report["uuid"].is_string());
    }
    assert_eq!(site.list().await["total"], 0);
}

#[tokio::test]
async fn repeated_group_channel_delivers_once_per_recipient_across_groups() {
    use futures_util::{SinkExt, StreamExt};
    use tokio::time::{Duration, timeout};
    use tokio_tungstenite::{connect_async, tungstenite::Message as Frame};

    let site = Site::new(false).await;
    let secret = "loopback-group-websocket-client";
    site.call(
        "POST",
        "/api/channels",
        json!({
            "name":"bot","kind":"websocket","secret":secret,"enabled":true
        }),
        201,
    )
    .await;
    let mut group = json!({"kind":"group","name":"alpha","enabled":true,
        "members":[{"id":2,"to":"user-a"},{"id":2,"to":"user-b"}]});
    site.call("POST", "/api/channels", group.clone(), 201).await;
    group["members"].as_array_mut().unwrap().reverse();
    let updated = site
        .call("PUT", "/api/channels/3", group.clone(), 200)
        .await;
    assert_eq!(updated["members"], group["members"]);
    group["name"] = json!("beta");
    site.call("POST", "/api/channels", group.clone(), 201).await;
    group["members"][1]["to"] = json!("user-b");
    site.call("PUT", "/api/channels/3", group, 400).await;

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = site.router.clone();
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let (mut client, _) = connect_async(format!(
        "ws://{addr}/api/register_client/bot?secret={secret}"
    ))
    .await
    .unwrap();
    timeout(Duration::from_secs(5), async {
        while let Some(frame) = client.next().await {
            if matches!(frame.unwrap(), Frame::Ping(_)) {
                client.flush().await.unwrap();
                break;
            }
        }
        let result = site
            .call(
                "POST",
                "/push",
                json!({"channel":"alpha,beta","content":"ok"}),
                200,
            )
            .await;
        let items = result["results"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["to"], "user-b");
        assert_eq!(items[1]["to"], "user-a");
        assert_ne!(items[0]["id"], items[1]["id"]);
        let mut users = Vec::new();
        while users.len() < 2 {
            if let Frame::Text(data) = client.next().await.unwrap().unwrap() {
                let frame: Value = serde_json::from_str(&data).unwrap();
                if frame["uuid"] == result["uuid"] {
                    users.push(frame["to"].as_str().unwrap().to_owned());
                }
            }
        }
        users.sort();
        assert_eq!(users, ["user-a", "user-b"]);
        let dedup = site
            .call(
                "POST",
                "/push",
                json!({"channel":"alpha","content":"override","to":"one|one"}),
                200,
            )
            .await;
        assert_eq!(dedup["results"].as_array().unwrap().len(), 1);
        assert_eq!(dedup["results"][0]["to"], "one");
        let token = site
            .call("POST", "/api/channels/3/token", Value::Null, 200)
            .await;
        let key = token["token"].as_str().unwrap();
        let report = reply(&site, "POST", "/push", key, json!({"content":"own"}), 200).await;
        assert_eq!(report["results"].as_array().unwrap().len(), 2);
        let status = reply(
            &site,
            "GET",
            &format!("/api/message/status/{}", report["uuid"].as_str().unwrap()),
            key,
            Value::Null,
            200,
        )
        .await;
        for user in ["user-a", "user-b"] {
            assert!(!report.to_string().contains(user));
            assert!(!status.to_string().contains(user));
        }
        reply(
            &site,
            "POST",
            "/push",
            key,
            json!({"content":"override","to":"a|b"}),
            403,
        )
        .await;
        assert_eq!(site.list().await["total"], 5);
    })
    .await
    .unwrap();
    server.abort();
    let _ = server.await;
}

#[tokio::test]
async fn repeated_group_targets_are_bounded_and_disabled_members_fail_atomically() {
    let site = Site::new(false).await;
    site.call("POST","/api/channels",json!({
        "name":"offline","kind":"websocket","secret":"loopback-group-websocket-key","enabled":true
    }),201).await;
    let members = (1..=16)
        .map(|i| json!({"id":2,"to":i.to_string()}))
        .collect::<Vec<_>>();
    let mut group = json!({"name":"team","kind":"group","enabled":true,"members":members});
    site.call("POST", "/api/channels", group.clone(), 201).await;
    group["members"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":1}));
    site.call("PUT", "/api/channels/3", group, 400).await;
    let send = json!({"content":"bound","channel":"team,本地收件箱"});
    site.call("POST", "/push", send, 400).await;
    assert_eq!(site.list().await["total"], 0);
    let result = site
        .call(
            "POST",
            "/push",
            json!({"content":"only","channel":"team"}),
            502,
        )
        .await;
    assert_eq!(result["results"].as_array().unwrap().len(), 16);
    assert_eq!(site.list().await["total"], 16);
    site.call(
        "PUT",
        "/api/channels/2",
        json!({"kind":"websocket","name":"offline","enabled":false}),
        200,
    )
    .await;
    site.call(
        "POST",
        "/push",
        json!({"content":"blocked","channel":"team"}),
        400,
    )
    .await;
    assert_eq!(site.list().await["total"], 16);
}

#[tokio::test]
async fn repeated_group_members_compare_effective_targets_without_exposing_defaults() {
    let site = Site::new(false).await;
    let tg=site.call("POST","/api/channels",json!({
        "name":"bot","kind":"telegram","secret":"123:abc","target":"secret-chat","enabled":true
    }),201).await;
    assert!(!tg.to_string().contains("secret-chat"));
    site.call(
        "POST",
        "/api/channels",
        json!({
            "name":"hook","kind":"webhook","secret":"https://example.org","enabled":true,
            "config":{"template":{"text":"$$to $content"}}
        }),
        201,
    )
    .await;
    let mut group = json!({"name":"group","kind":"group","enabled":true,
        "members":[{"id":2},{"id":2,"to":"secret-chat"}]});
    site.call("POST", "/api/channels", group.clone(), 400).await;
    group["members"] = json!([{"id":3,"to":"a"},{"id":3,"to":"b"}]);
    site.call("POST", "/api/channels", group.clone(), 400).await;
    site.call(
        "PUT",
        "/api/channels/3",
        json!({"name":"hook","kind":"webhook","enabled":true,
        "config":{"template":{"text":"$content","destination":"$to"}}}),
        200,
    )
    .await;
    site.call("POST", "/api/channels", group, 201).await;
    assert_eq!(site.list().await["total"], 0);
}

#[tokio::test]
async fn editing_a_channel_cannot_collapse_independent_group_destinations() {
    let site = Site::new(false).await;
    let mut hook = json!({"name":"endpoint","kind":"webhook","enabled":true,"secret":"https://example.org/notify",
        "config":{"template":{"recipient":"$to"}}});
    site.call("POST", "/api/channels", hook.clone(), 201).await;
    site.call(
        "POST",
        "/api/channels",
        json!({"name":"ops","kind":"group","enabled":true,
        "members":[{"id":2,"to":"a"},{"id":2,"to":"b"}]}),
        201,
    )
    .await;
    hook["config"]["template"] = json!({"body":"$content"});
    site.call("PUT", "/api/channels/2", hook, 400).await;
    let list = site.call("GET", "/api/channels", Value::Null, 200).await;
    assert_eq!(list[1]["config"]["template"]["recipient"], "$to");
}

#[tokio::test]
async fn overlapping_email_lists_fail_before_any_message_is_reserved() {
    let site = Site::new(true).await;
    site.call(
        "POST",
        "/api/channels",
        json!({"name":"mail","kind":"smtp","enabled":true,
        "target":"a@example.org|b@example.org",
        "config":{"server":"127.0.0.1","from":"from@example.org","port":465,"tls":"tls"}}),
        201,
    )
    .await;
    let group = |name: &str, members: Value| json!({"name":name,"kind":"group","enabled":true,"members":members});
    for list in [
        "b@example.org",
        "b@example.org|a@example.org",
        "b@example.org|c@example.org",
        "b@EXAMPLE.org|c@example.org",
        "c@example.org|c@EXAMPLE.ORG",
    ] {
        site.call(
            "POST",
            "/api/channels",
            group("overlap", json!([{"id":2},{"id":2,"to":list}])),
            400,
        )
        .await;
    }
    site.call(
        "POST",
        "/api/channels",
        group("more", json!([{"id":2,"to":"b@example.org|c@example.org"}])),
        201,
    )
    .await;
    site.call(
        "POST",
        "/push",
        json!({"content":"no duplicates","channel":"more,mail","async":true}),
        400,
    )
    .await;
    assert_eq!(site.list().await["total"], 0);
}

#[test]
fn comparison_keeps_opaque_recipients_and_canonicalizes_address_sets() {
    let mut seen = delivery::Recipients::default();
    let mut channel = store::Channel {
        id: 2,
        kind: "smtp".into(),
        target: "Mai@example.org|kai@example.org".into(),
        ..Default::default()
    };
    assert!(seen.insert(&channel, "").unwrap());
    assert!(
        !seen
            .insert(&channel, "kai@example.org|Mai@EXAMPLE.ORG")
            .unwrap()
    );
    assert!(seen.insert(&channel, "mai@example.org").unwrap());
    assert!(
        seen.insert(&channel, "new@example.org|kai@example.org")
            .is_err()
    );
    channel.id = 3;
    channel.kind = "websocket".into();
    for opaque in ["a|b", "b|a", "a", "@all"] {
        assert!(seen.insert(&channel, opaque).unwrap());
    }
    channel.id = 4;
    channel.kind = "wecom_app".into();
    assert!(seen.insert(&channel, "@all").unwrap());
    assert!(seen.insert(&channel, "someone").is_err());
}

#[tokio::test]
async fn unrecorded_fanout_preserves_input_order_when_jobs_finish_out_of_order() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let service = Router::new().fallback(post(|| async {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        StatusCode::NO_CONTENT
    }));
    let task = tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
    let site = Site::new(true).await;
    site.call(
        "POST",
        "/api/channels",
        json!({"name":"slow","kind":"webhook","secret":address,"enabled":true}),
        201,
    )
    .await;
    site.call("POST","/api/channels",json!({"name":"offline","kind":"websocket","secret":"unrecorded-offline-socket","enabled":true}),201).await;
    site.call("PUT", "/api/channels/2/default", Value::Null, 204)
        .await;
    let mut cfg = site.call("GET", "/api/settings", Value::Null, 200).await;
    cfg["persist"] = json!(false);
    site.call("PUT", "/api/settings", cfg, 200).await;
    let result = site
        .call(
            "POST",
            "/push",
            json!({"content":"two targets","channel":"slow,offline"}),
            502,
        )
        .await;
    assert_eq!(result["persisted"], false);
    assert_eq!(result["results"][0]["channel"], "slow");
    assert_eq!(result["results"][0]["status"], "success");
    assert_eq!(result["results"][1]["channel"], "offline");
    assert_eq!(result["results"][1]["status"], "failed");
    assert_eq!(site.list().await["total"], 0);
    task.abort();
}

#[tokio::test]
async fn concurrent_reservations_cannot_overfill_the_final_queue_slot() {
    let db = store::Db::test().await;
    db.run(async |tx| {
        let level: String = tx
            .query_one("SHOW transaction_isolation", &[])
            .await?
            .try_get(0)?;
        assert_eq!(level, "read committed");
        tx.batch_execute(
            "INSERT INTO messages(channel_id,channel,kind,title,content,queued)
             SELECT 1,'inbox','inbox','','queued',true FROM generate_series(1,1023)",
        )
        .await?;
        Ok(())
    })
    .await
    .unwrap();
    let reserve = || {
        let plan = input::Input {
            content: "last".into(),
            asynchronous: true,
            ..Default::default()
        }
        .normalize(false)
        .unwrap();
        db.reserve(auth::Scope::All, plan, Arc::new(Semaphore::new(1)))
    };
    let (a, b) = tokio::join!(reserve(), reserve());
    assert!(matches!(
        (a, b),
        (Ok(_), Err(Error(StatusCode::TOO_MANY_REQUESTS, _)))
            | (Err(Error(StatusCode::TOO_MANY_REQUESTS, _)), Ok(_))
    ));
    assert_eq!(db.history(Default::default()).await.unwrap().total, 1024);
}
