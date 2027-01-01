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
