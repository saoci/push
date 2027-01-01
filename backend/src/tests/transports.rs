use super::*;
use tokio::time::{Duration, timeout};

#[tokio::test]
async fn local_onebot_bark_and_template_requests() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (tx, mut rx) = tokio::sync::mpsc::channel(4);
    let receive = move |uri: axum::http::Uri,
                        headers: axum::http::HeaderMap,
                        Json(doc): Json<Value>| async move {
        let auth = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        tx.send((uri.path().to_owned(), auth, doc)).await.unwrap();
        Json(json!({"code":200,"retcode":0,"status":"ok"}))
    };
    let receiver = Router::new().fallback(post(receive));
    let task = tokio::spawn(async move { axum::serve(listener, receiver).await.unwrap() });
    let site = Site::new(true).await;
    for body in [
        json!({"name":"QQ","kind":"onebot","secret":"api-key","config":{"server":url},"target":"group_10001","enabled":true}),
        json!({"name":"bark","kind":"bark","secret":"device","config":{"server":url},"enabled":true}),
        json!({"name":"hook","kind":"webhook","secret":format!("{url}/custom"),"config":{"template":{"data":["$content","$title","$url","$channel"]}},"enabled":true}),
    ] {
        site.call("POST", "/api/channels", body, 201).await;
    }
    let data = json!({"title":"更新","content":"A \"$url\"\nB","channel":"QQ,bark,hook","url":"https://example.org"});
    let result = site.call("POST", "/push", data, 200).await;
    assert_eq!(result["results"].as_array().unwrap().len(), 3);
    let mut received = std::collections::HashSet::new();
    for _ in 0..3 {
        let (path, auth, body) = timeout(Duration::from_secs(3), rx.recv())
            .await
            .unwrap()
            .unwrap();
        match path.as_str() {
            "/push" => {
                assert_eq!(body["device_key"], "device");
                assert_eq!(body["url"], "https://example.org");
            }
            "/custom" => assert_eq!(
                body,
                json!({"data":["A \"$url\"\nB","更新","https://example.org","hook"]})
            ),
            "/send_msg" => {
                assert_eq!(body["group_id"], 10001);
                assert_eq!(body["auto_escape"], true);
                assert_eq!(auth, "Bearer api-key");
            }
            _ => panic!("unexpected endpoint"),
        }
        assert!(received.insert(path));
    }
    let settings =
        json!({"persist":false,"share":false,"base_url":"","retention_days":0,"rpm":120});
    site.call("PUT", "/api/channels/4/default", Value::Null, 204)
        .await;
    site.call("PUT", "/api/settings", settings, 200).await;
    site.call(
        "POST",
        "/push",
        json!({"channel":"hook","content":"private"}),
        200,
    )
    .await;
    assert_eq!(site.list().await["total"], 3);
    task.abort();
}

#[tokio::test]
async fn websocket_requires_key_and_reports_offline() {
    use futures_util::StreamExt;
    use tokio_tungstenite::{connect_async, tungstenite::Message as Frame};
    let site = Site::new(false).await;
    let key = "sample-socket-key-never-used-in-prod";
    let ch = json!({"name":"desktop","kind":"websocket","secret":key,"enabled":true});
    site.call("POST", "/api/channels", ch.clone(), 201).await;
    site.call("POST", "/api/channels/2/test", Value::Null, 502)
        .await;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = site.router.clone();
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let url = format!("ws://{addr}/api/register_client/desktop?secret=");
    assert!(connect_async(format!("{url}other")).await.is_err());
    let (mut socket, _) = connect_async(format!("{url}{key}")).await.unwrap();
    let next_text = async {
        while let Some(Ok(frame)) = socket.next().await {
            match frame {
                Frame::Ping(_) => {
                    let _ = futures_util::SinkExt::flush(&mut socket).await;
                    site.call(
                        "POST",
                        "/push",
                        json!({"channel":"desktop","content":"**ready**","render_mode":"markdown"}),
                        200,
                    )
                    .await;
                }
                Frame::Text(data) => return serde_json::from_str::<Value>(&data).unwrap(),
                _ => (),
            }
        }
        panic!("no frame")
    };
    let payload = timeout(Duration::from_secs(4), next_text).await.unwrap();
    assert_eq!(payload["content"], "**ready**");
    assert!(
        payload["html_content"]
            .as_str()
            .unwrap()
            .contains("<strong>ready</strong>")
    );
    let mut updated = ch;
    updated["secret"] = json!("replacement-socket-secret-for-test");
    site.call("PUT", "/api/channels/2", updated, 200).await;
    site.call("POST", "/api/channels/2/test", Value::Null, 502)
        .await;
    server.abort();
}

#[tokio::test]
async fn websocket_selects_a_unique_channel_even_when_keys_are_shared() {
    use tokio_tungstenite::{
        connect_async,
        tungstenite::{Error, client::IntoClientRequest},
    };
    let site = Site::new(false).await;
    let key = "websocket-key-for-test-clients";
    for name in ["desktop", "mobile"] {
        site.call(
            "POST",
            "/api/channels",
            json!({"name":name,"kind":"websocket","enabled":true,"secret":key}),
            201,
        )
        .await;
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let url = format!(
        "ws://{}/api/register_client",
        listener.local_addr().unwrap()
    );
    let router = site.router.clone();
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    for path in ["admin", "admin?channel=other", "mobile?channel=desktop"] {
        let mut req = format!("{url}/{path}").into_client_request().unwrap();
        req.headers_mut()
            .insert("Authorization", format!("Bearer {key}").parse().unwrap());
        assert!(matches!(connect_async(req).await, Err(Error::Http(resp)) if resp.status() == 401));
    }
    let (mut client, _) = connect_async(format!("{url}/admin?channel=mobile&secret={key}"))
        .await
        .unwrap();
    use futures_util::StreamExt;
    timeout(Duration::from_secs(4), client.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    site.call("POST", "/api/channels/2/test", Value::Null, 502)
        .await;
    site.call("POST", "/api/channels/3/test", Value::Null, 200)
        .await;
    server.abort();
}

#[tokio::test]
async fn smtp_loopback_relay_receives_multipart_message() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let relay = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let (read, mut write) = socket.into_split();
        let mut read = BufReader::new(read).lines();
        write.write_all(b"220 localhost ESMTP\r\n").await.unwrap();
        let mut msg = String::new();
        let mut recipient = String::new();
        while let Some(line) = read.next_line().await.unwrap() {
            if line.starts_with("RCPT TO:") {
                recipient = line.clone()
            }
            if line == "DATA" {
                write.write_all(b"354 end with dot\r\n").await.unwrap();
                while let Some(line) = read.next_line().await.unwrap() {
                    if line == "." {
                        break;
                    }
                    msg.push_str(&line);
                }
            }
            if line == "QUIT" {
                let _ = write.write_all(b"221 Bye\r\n").await;
                break;
            }
            write.write_all(b"250 OK\r\n").await.unwrap();
        }
        (recipient, msg)
    });
    let channel = json!({"kind":"smtp","name":"mail","target":"desk@example.org","enabled":true,
        "config":{"from":"bot@example.org","server":"127.0.0.1","port":port,"tls":"plain"}});
    let restricted = Site::new(false).await;
    restricted
        .call("POST", "/api/channels", channel.clone(), 400)
        .await;
    let site = Site::new(true).await;
    site.call("POST", "/api/channels", channel, 201).await;
    site.call("POST","/push",json!({"title":"Backup","content":"**done**","render_mode":"markdown","channel":"mail","to":"duty@example.org"}),200).await;
    let (recipient, email) = timeout(Duration::from_secs(3), relay)
        .await
        .unwrap()
        .unwrap();
    assert!(recipient.contains("duty@example.org"));
    assert!(
        email.contains("Subject: Backup")
            && email.contains("multipart/alternative")
            && email.contains("text/html")
    );
}

#[tokio::test]
async fn summary_only_survives_templates_without_duplicating_plain_messages() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (tx, mut rx) = tokio::sync::mpsc::channel(4);
    let endpoint = Router::new().fallback(post(move |Json(doc): Json<Value>| async move {
        tx.send(doc).await.unwrap();
        StatusCode::NO_CONTENT
    }));
    let task = tokio::spawn(async move { axum::serve(listener, endpoint).await.unwrap() });
    let site = Site::new(true).await;
    for (name, template) in [
        ("plain", Value::Null),
        ("custom", json!({"text":"$description","body":"$content"})),
    ] {
        site.call("POST","/api/channels",json!({"name":name,"kind":"webhook","enabled":true,"secret":url,"config":{"template":template}}),201).await;
    }
    for (path, field) in [("/push/admin", "description"), ("/push", "short")] {
        site.call(
            "POST",
            path,
            json!({"async":true,field:"test","channel":"plain,custom"}),
            if path == "/push" { 202 } else { 200 },
        )
        .await;
        let mut bodies = Vec::new();
        for _ in 0..2 {
            bodies.push(
                timeout(Duration::from_secs(3), rx.recv())
                    .await
                    .unwrap()
                    .unwrap(),
            );
        }
        assert!(bodies.contains(&json!({"text":"test","body":"test"})));
        assert!(bodies.contains(&json!({"channel":"plain","content":"test","title":""})));
    }
    let preview = site
        .call(
            "POST",
            "/api/preview",
            json!({"description":"test","render_mode":"markdown"}),
            200,
        )
        .await;
    assert_eq!(preview["html"].as_str().unwrap().matches("test").count(), 1);
    task.abort();
}

#[tokio::test]
async fn configured_webhook_receipts_distinguish_rejection_from_missing_confirmation() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let endpoint = Router::new().fallback(post(|Json(doc):Json<Value>|async move{
        Json(match doc["content"].as_str().unwrap() {
            "accepted" => json!({"result":{"success":true,"code":0}}),
            "rejected" => json!({"result":{"success":false,"code":400,"reason":"invalid token: private-value"}}),
            "invalid" => json!({"result":{"success":"true"}}),
            _=> json!({}),
        })
    }));
    let task = tokio::spawn(async move { axum::serve(listener, endpoint).await.unwrap() });
    let site = Site::new(true).await;
    let mut ch = json!({"kind":"webhook","name":"hook","secret":url,"enabled":true,
      "config":{"receipt":{"path":"result.success","equals":true,"error_path":"/result/code"}}});
    site.call("POST", "/api/channels", ch.clone(), 201).await;
    for (content, expected, kind) in [
        ("accepted", 200, Value::Null),
        ("rejected", 502, json!("rejected")),
        ("missing", 502, json!("unknown")),
        ("invalid", 502, json!("unknown")),
    ] {
        let msg = site
            .call(
                "POST",
                "/push",
                json!({"channel":"hook","content":content}),
                expected,
            )
            .await;
        assert_eq!(msg["results"][0]["failure_kind"], kind);
        if content == "rejected" {
            assert!(msg["results"][0]["error"].as_str().unwrap().contains("400"));
        }
    }
    ch["config"]["receipt"] =
        json!({"path":"/result/code","equals":0,"error_path":"result.reason"});
    site.call("PUT", "/api/channels/2", ch.clone(), 200).await;
    let report = site
        .call(
            "POST",
            "/push",
            json!({"channel":"hook","content":"rejected"}),
            502,
        )
        .await;
    assert!(!report.to_string().contains("private-value"));
    let error = report["results"][0]["error"].as_str().unwrap();
    let diagnostic = delivery::diagnostic("webhook", "rejected", error);
    assert_eq!(diagnostic.code.as_deref(), Some("400"));
    assert!(error.contains("凭据"));
    assert!(!diagnostic.retry_recommended);
    for path in ["", "x..y", "/bad~4"] {
        ch["config"]["receipt"]["path"] = json!(path);
        site.call("PUT", "/api/channels/2", ch.clone(), 400).await;
    }
    task.abort();
}

#[tokio::test]
async fn a_rejected_bark_continuation_stops_the_remaining_parts_and_prevents_batch_retry() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let endpoint = Router::new().route(
        "/push",
        post(move |Json(doc): Json<Value>| async move {
            let code = if doc["title"] == "警报" { 200 } else { 403 };
            tx.send(doc).unwrap();
            Json(json!({"code":code,"message":"private data"}))
        }),
    );
    let task = tokio::spawn(async move { axum::serve(listener, endpoint).await.unwrap() });
    let site = Site::new(true).await;
    site.call(
        "POST",
        "/api/channels",
        json!({
            "name":"phone","kind":"bark","enabled":true,"secret":"device","config":{"server":url}
        }),
        201,
    )
    .await;
    let report = site
        .call(
            "POST",
            "/push",
            json!({
                "title":"警报","content":"中".repeat(5000),"channel":"phone"
            }),
            502,
        )
        .await;
    let result = &report["results"][0];
    assert_eq!(result["failure_kind"], "partial");
    let error = result["error"].as_str().unwrap();
    assert!(error.contains("前 1 段") && error.contains("403"));
    assert!(!error.contains("private"));
    assert_eq!(rx.try_recv().unwrap()["title"], "警报");
    assert_eq!(rx.try_recv().unwrap()["title"], "");
    assert!(rx.try_recv().is_err());
    let path = format!("/api/message/{}/retry", report["uuid"].as_str().unwrap());
    assert_eq!(
        site.request("POST", &path, PUSH, "", "").await.status(),
        409
    );
    task.abort();
}

#[tokio::test]
async fn custom_webhook_methods_and_credentials_are_write_only_and_survive_edits() {
    use axum::http::{HeaderMap, Method, Uri};
    use base64::{Engine, engine::general_purpose::STANDARD};
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let service = Router::new().fallback(
        move |method: Method, uri: Uri, headers: HeaderMap, Json(body): Json<Value>| async move {
            tx.send((method, uri, headers, body)).unwrap();
            Json(json!({"accepted":true}))
        },
    );
    let server = tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
    let site = Site::new(true).await;
    let request = json!({"name":"integration","kind":"webhook","enabled":true,"secret":format!("{url}/endpoint"),
        "config":{"receipt":{"path":"accepted","equals":true},"template":{"body":"$content"},
          "http":{"method":"PUT","timeout_seconds":4,
            "auth":{"kind":"basic","username":"private-account","password":"private-pass"},
            "headers":[{"name":"X-API-Key","value":"private-header"}]}}});
    let hidden = |data: &Value| {
        let text = data.to_string();
        for value in [
            "private-account",
            "private-pass",
            "private-header",
            "private-bearer",
            "/endpoint",
        ] {
            assert!(!text.contains(value));
        }
    };
    let created = site
        .call("POST", "/api/channels", request.clone(), 201)
        .await;
    hidden(&created);
    let listing = site.call("GET", "/api/channels", Value::Null, 200).await;
    hidden(&listing);
    let fields = &listing[1]["config"]["http"];
    assert_eq!(fields["auth"], json!({"kind":"basic"}));
    assert_eq!(fields["headers"], json!([{"name":"X-API-Key"}]));
    assert_eq!(fields["timeout_seconds"], 4);
    let stored =
        tokio_rusqlite::rusqlite::Connection::open(site._data.path().join("push.db")).unwrap();
    let config: String = stored
        .query_row("SELECT config FROM channels WHERE id=2", [], |r| r.get(0))
        .unwrap();
    let stored_http = serde_json::from_str::<Value>(&config).unwrap();
    assert_eq!(stored_http["http"], request["config"]["http"]);

    let copied = site
        .call(
            "POST",
            "/api/channels/2/copy",
            json!({"name":"backup"}),
            201,
        )
        .await;
    hidden(&copied);
    assert!(copied["connection_key"].is_null());
    let copies = site.call("GET", "/api/channels", Value::Null, 200).await;
    hidden(&copies);
    assert_eq!(copies[2]["enabled"], false);
    assert_eq!(copies[2]["config"]["http"], *fields);
    let copy_config: String = stored
        .query_row("SELECT config FROM channels WHERE id=3", [], |r| r.get(0))
        .unwrap();
    assert_eq!(copy_config, config);
    let changed =
        json!({"name":"backup","kind":"webhook","enabled":true,"secret":format!("{url}/other")});
    hidden(&site.call("PUT", "/api/channels/3", changed, 400).await);

    let push = json!({"content":"notice","channel":"integration"});
    let mut edit =
        json!({"name":"integration","kind":"webhook","enabled":true,"config":listing[1]["config"]});
    let auth = format!("Basic {}", STANDARD.encode("private-account:private-pass"));
    for method in [Method::PUT, Method::PATCH] {
        if method == Method::PATCH {
            edit["config"]["http"]["method"] = json!("PATCH");
            edit["config"]["http"]["headers"] = json!([{"name":"x-api-key","value":""}]);
            hidden(&site.call("PUT", "/api/channels/2", edit.clone(), 200).await);
        }
        hidden(&site.call("POST", "/push", push.clone(), 200).await);
        let (sent, path, headers, body) = rx.try_recv().unwrap();
        assert_eq!(sent, method);
        assert_eq!(path.path(), "/endpoint");
        assert_eq!(headers["content-type"], "application/json");
        assert_eq!(headers["authorization"], auth.as_str());
        assert_eq!(headers["x-api-key"], "private-header");
        assert_eq!(body, json!({"body":"notice"}));
    }

    edit["config"]["http"]["auth"] = json!({"kind":"bearer","token":"private-bearer"});
    hidden(&site.call("PUT", "/api/channels/2", edit.clone(), 200).await);
    let unchanged =
        json!({"name":"integration","kind":"webhook","enabled":true,"note":"same target"});
    hidden(
        &site
            .call("PUT", "/api/channels/2", unchanged.clone(), 200)
            .await,
    );
    let mut moved = unchanged;
    moved["secret"] = json!(format!("{url}/new"));
    hidden(
        &site
            .call("PUT", "/api/channels/2", moved.clone(), 400)
            .await,
    );
    moved["config"] = json!({"http":{"auth":{"kind":"bearer","token":""},"headers":[]}});
    hidden(
        &site
            .call("PUT", "/api/channels/2", moved.clone(), 400)
            .await,
    );
    moved["config"] = json!({"http":{"auth":{"kind":"none"}}});
    hidden(
        &site
            .call("PUT", "/api/channels/2", moved.clone(), 400)
            .await,
    );
    hidden(&site.call("POST", "/push", push.clone(), 200).await);
    let (_, uri, headers, _) = rx.try_recv().unwrap();
    assert_eq!(uri.path(), "/endpoint");
    assert_eq!(headers["authorization"], "Bearer private-bearer");
    assert_eq!(headers["x-api-key"], "private-header");

    moved["config"] = json!({"http":{"method":"PATCH",
        "auth":{"kind":"bearer","token":"replacement-token"},
        "headers":[{"name":"X-API-Key","value":"replacement-header"}]}});
    let changed = site
        .call("PUT", "/api/channels/2", moved.clone(), 200)
        .await;
    assert!(!changed.to_string().contains("replacement-"));
    hidden(&site.call("POST", "/push", push.clone(), 200).await);
    let (method, uri, headers, _) = rx.try_recv().unwrap();
    assert_eq!(method, Method::PATCH);
    assert_eq!(uri.path(), "/new");
    assert_eq!(headers["authorization"], "Bearer replacement-token");
    assert_eq!(headers["x-api-key"], "replacement-header");

    moved["config"] = json!({"http":{"auth":{"kind":"none"},"headers":[]}});
    hidden(&site.call("PUT", "/api/channels/2", moved, 200).await);
    hidden(&site.call("POST", "/push", push, 200).await);
    let (method, path, headers, _) = rx.try_recv().unwrap();
    assert_eq!(method, Method::POST);
    assert_eq!(path.path(), "/new");
    assert!(!headers.contains_key("authorization") && !headers.contains_key("x-api-key"));
    let config: String = stored
        .query_row("SELECT config FROM channels WHERE id=2", [], |r| r.get(0))
        .unwrap();
    hidden(&json!(config));
    assert!(!config.contains("replacement-"));
    hidden(&site.list().await);
    server.abort();
    let _ = server.await;
}

#[tokio::test]
async fn unsafe_webhook_options_are_rejected_before_dispatch() {
    let site = Site::new(true).await;
    let mut ch =
        json!({"kind":"webhook","name":"hook","enabled":true,"secret":"https://example.org"});
    for name in [
        "Host",
        "content_length",
        "AUTHORIZATION",
        "x-Forwarded-FOR",
        "X_REAL_IP",
        "Forwarded",
        "Via",
        "Proxy-Authorization",
        "Upgrade",
        "Connection",
        "Transfer-Encoding",
        "Cookie",
        "Expect",
        "Content-Type",
        "Content-Encoding",
        "X-HTTP-Method-Override",
        "TE",
        "Sec-WebSocket-Key",
        "X bad",
        "",
    ] {
        ch["config"]["http"] = json!({"headers":[{"name":name,"value":"private-header"}]});
        let err = site.call("POST", "/api/channels", ch.clone(), 400).await;
        assert!(!err.to_string().contains("private-header"));
    }
    let many: Vec<_> = (0..17)
        .map(|i| json!({"name":format!("X-Header-{i}"),"value":"v"}))
        .collect();
    let large: Vec<_> = (0..4)
        .map(|i| json!({"name":format!("X-{i}"),"value":"x".repeat(2048)}))
        .collect();
    for http in [
        json!({"method":"GET"}),
        json!({"method":"DELETE"}),
        json!({"timeout_seconds":0}),
        json!({"timeout_seconds":31}),
        json!({"headers":[{"name":"X-Secret","value":"oops\r\nX-Next: private-header"}]}),
        json!({"headers":[{"name":"X-Secret","value":""}]}),
        json!({"headers":[{"name":"X-Secret","value":"a"},{"name":"x-secret","value":"b"}]}),
        json!({"headers":many}),
        json!({"headers":large}),
        json!({"auth":{"kind":"basic","username":"alice:admin","password":"private-header"}}),
        json!({"auth":{"kind":"basic","username":"","password":"private-header"}}),
        json!({"auth":{"kind":"bearer","token":"line\nprivate-header"}}),
        json!({"auth":{"kind":"bearer","token":""}}),
        json!({"auth":{"kind":"none","token":"private-header"}}),
        json!({"auth":{"kind":"unsupported","token":"private-header"}}),
    ] {
        ch["config"]["http"] = http;
        let err = site.call("POST", "/api/channels", ch.clone(), 400).await;
        assert!(!err.to_string().contains("private-header"));
    }
    ch["config"]["http"] = json!({"auth":{"kind":"bearer","token":"private-header"}});
    for url in [
        "http://example.org/",
        "http://8.8.8.8/",
        "http://[2606:4700::1]/",
        "http://localhost.example.org/",
    ] {
        ch["secret"] = json!(url);
        site.call("POST", "/api/channels", ch.clone(), 400).await;
    }
    ch["secret"] = json!("http://127.0.0.1:1234");
    Site::new(false)
        .await
        .call("POST", "/api/channels", ch.clone(), 400)
        .await;
    ch["secret"] = json!("https://example.org");
    site.call("POST", "/api/channels", ch.clone(), 201).await;
    ch["kind"] = json!("websocket");
    ch["secret"] = json!("client-key-not-for-webhook-settings");
    ch["name"] = json!("socket");
    site.call("POST", "/api/channels", ch, 400).await;
}

#[tokio::test]
async fn custom_webhooks_never_follow_redirects_and_bound_slow_receivers() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let calls = Arc::new(AtomicUsize::new(0));
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let count = calls.clone();
    let service = Router::new().fallback(move |uri: axum::http::Uri| async move {
        count.fetch_add(1, Ordering::SeqCst);
        let code = match uri.path() {
            "/redirect" => StatusCode::TEMPORARY_REDIRECT,
            "/slow" => {
                tokio::time::sleep(Duration::from_secs(6)).await;
                StatusCode::OK
            }
            "/reject" => StatusCode::UNAUTHORIZED,
            _ => StatusCode::OK,
        };
        (
            code,
            [(header::LOCATION, "/never")],
            Json(json!({"message":"redirect-secret-token"})),
        )
    });
    let server = tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
    let site = Site::new(true).await;
    for (name, kind) in [
        ("redirect", "unknown"),
        ("reject", "rejected"),
        ("slow", "unknown"),
    ] {
        site.call(
            "POST",
            "/api/channels",
            json!({"name":name,"kind":"webhook","enabled":true,
            "secret":format!("{base}/{name}"),"config":{"http":{"method":"PUT","timeout_seconds":1,
                "auth":{"kind":"bearer","token":"redirect-secret-token"}}}}),
            201,
        )
        .await;
        let doc = timeout(
            Duration::from_secs(4),
            site.call(
                "POST",
                "/push",
                json!({"channel":name,"content":"notice"}),
                502,
            ),
        )
        .await
        .unwrap();
        assert_eq!(doc["results"][0]["failure_kind"], kind);
        assert!(!doc.to_string().contains("redirect-secret-token"));
    }
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    server.abort();
    let _ = server.await;
}
