use super::*;
use futures_util::{SinkExt, StreamExt};
use tokio::time::{Duration, timeout};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message as Frame,
};

const KEY: &str = "ws-key-for-the-channel-management-tests";
const CONNECTIONS: &str = "/api/channels/connections";
const ENABLED: &str = "/api/channels/enabled";

fn socket(name: &str) -> Value {
    json!({"name":name,"kind":"websocket","secret":KEY,"enabled":true,"note":"notice"})
}

#[tokio::test]
async fn channel_copy_keeps_private_configuration_and_resets_default_and_tokens() {
    let site = Site::new(false).await;
    for (method, path) in [
        ("POST", "/api/channels/2/copy"),
        ("PUT", ENABLED),
        ("GET", CONNECTIONS),
    ] {
        assert_eq!(
            site.request(method, path, PUSH, "application/json", "{}")
                .await
                .status(),
            401
        );
    }
    site.call(
        "POST",
        "/api/channels/1/copy",
        json!({"name":"forbidden"}),
        400,
    )
    .await;
    site.call("POST", "/api/channels", socket("desk"), 201)
        .await;
    let group = json!({"name":"alerts","kind":"group","enabled":true,"members":[{"id":2,"to":"B"},{"id":2,"to":"A"}]});
    site.call("POST", "/api/channels", group.clone(), 201).await;
    site.call("PUT", "/api/channels/3/default", Value::Null, 204)
        .await;
    site.call("POST", "/api/channels/3/token", Value::Null, 200)
        .await;
    let result = site
        .call("POST", "/api/channels/3/copy", json!({"name":"other"}), 201)
        .await;
    assert_eq!(result, json!({"id":4,"name":"other","connection_key":null}));
    let copy = site
        .call(
            "POST",
            "/api/channels/2/copy",
            json!({"name":"office"}),
            201,
        )
        .await;
    let key = copy["connection_key"].as_str().unwrap();
    assert_ne!(key, KEY);
    assert_eq!(key.len(), 64);
    let list = site.call("GET", "/api/channels", Value::Null, 200).await;
    assert!(!list.to_string().contains(KEY) && !list.to_string().contains(key));
    assert_eq!(list[2]["is_default"], true);
    assert_eq!(list[2]["has_token"], true);
    assert_eq!(list[3]["members"], group["members"]);
    assert_eq!(list[4]["note"], "notice");
    for i in [3, 4] {
        assert_eq!(list[i]["enabled"], false);
        assert_eq!(list[i]["is_default"], false);
        assert_eq!(list[i]["has_token"], false);
    }
    for (name, status) in [("desk", 409), (" ", 400), ("a,b", 400)] {
        site.call("POST", "/api/channels/2/copy", json!({"name":name}), status)
            .await;
    }
    site.call("PUT", ENABLED, json!({"ids":[5],"enabled":true}), 200)
        .await;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let url = format!(
        "ws://{}/api/register_client/office?secret=",
        listener.local_addr().unwrap()
    );
    let router = site.router.clone();
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    assert!(connect_async(format!("{url}{KEY}")).await.is_err());
    let mut client = connect(&format!("{url}{key}")).await;
    client.close(None).await.unwrap();
    task.abort();
}

#[tokio::test]
async fn copied_bot_keeps_signing_key_but_serialization_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let db = store::Db::open(dir.path().join("push.db")).await.unwrap();
    let source=db.save(None,serde_json::from_value(json!({
        "kind":"dingtalk","name":"bot","enabled":true,"secret":"https://oapi.dingtalk.com/robot/send?access_token=private",
        "signing_key":"private-signature","note":"production"
    })).unwrap(), false).await.unwrap();
    let (copy, key) = db
        .copy_channel(source.id, "copy".into(), false)
        .await
        .unwrap();
    assert!(key.is_none());
    assert_eq!(copy.secret, source.secret);
    assert_eq!(copy.signing_key, source.signing_key);
    assert!(copy.signed && !copy.enabled);
    assert!(!json!(copy).to_string().contains("private"));
}

#[tokio::test]
async fn bulk_toggle_rolls_back_on_invalid_members_default_dependencies_and_queue() {
    let dir = tempfile::tempdir().unwrap();
    let db = store::Db::open(dir.path().join("push.db")).await.unwrap();
    for raw in [
        socket("desk"),
        socket("phone"),
        json!({
            "name":"alerts","kind":"group","enabled":true,"members":[{"id":2}]
        }),
    ] {
        db.save(None, serde_json::from_value(raw).unwrap(), false)
            .await
            .unwrap();
    }
    db.set_default(4).await.unwrap();
    for ids in [
        vec![],
        vec![3, 3],
        vec![3, 1],
        vec![3, 42],
        vec![3, 2],
        vec![3, 4],
    ] {
        assert!(db.set_channels_enabled(ids, false, false).await.is_err());
        assert!(db.channels().await.unwrap().iter().all(|ch| ch.enabled));
    }
    db.set_default(1).await.unwrap();
    let plan = input::Input {
        channel: Some("alerts".into()),
        asynchronous: true,
        content: "test".into(),
        ..Default::default()
    }
    .normalize(false)
    .unwrap();
    db.reserve(auth::Scope::All, plan, Arc::new(Semaphore::new(1)))
        .await
        .unwrap();
    for id in [2, 4] {
        assert!(
            db.set_channels_enabled(vec![3, id], false, false)
                .await
                .is_err()
        );
        assert!(db.channels().await.unwrap().iter().all(|ch| ch.enabled));
    }
    let task = db.claim().await.unwrap().unwrap();
    db.finish(task.message, None).await.unwrap();
    let ids = vec![3, 2, 4];
    assert_eq!(
        db.set_channels_enabled(ids.clone(), false, false)
            .await
            .unwrap(),
        ids
    );
    assert!(
        db.set_channels_enabled(ids.clone(), false, false)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        db.channels().await.unwrap()[1..]
            .iter()
            .all(|ch| !ch.enabled)
    );
    assert_eq!(
        db.set_channels_enabled(ids.clone(), true, false)
            .await
            .unwrap(),
        ids
    );
    assert!(db.channels().await.unwrap().iter().all(|ch| ch.enabled));
}

type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;
async fn connect(url: &str) -> Socket {
    let (mut client, _) = connect_async(url).await.unwrap();
    let frame = timeout(Duration::from_secs(2), client.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(matches!(frame, Frame::Ping(_)));
    client.flush().await.unwrap();
    client
}

async fn expect_close(socket: &mut Socket, code: u16, reason: &str) {
    let frame = timeout(Duration::from_secs(2), socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let Frame::Close(Some(close)) = frame else {
        panic!("expected a close frame, got {frame:?}")
    };
    assert_eq!(u16::from(close.code), code);
    assert!(close.reason.contains(reason));
}

async fn status(site: &Site) -> Value {
    let items = site.call("GET", CONNECTIONS, Value::Null, 200).await;
    assert!(!items.to_string().contains(KEY));
    assert_eq!(items[0].as_object().unwrap().len(), 7);
    assert_eq!(items[0]["channel_id"], 2);
    items[0].clone()
}

#[tokio::test]
async fn websocket_lifecycle_reports_heartbeat_and_notifies_only_the_displaced_client() {
    let site = Site::new(false).await;
    site.call("POST", "/api/channels", socket("desk"), 201)
        .await;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let url = format!(
        "ws://{}/api/register_client/desk?secret=",
        listener.local_addr().unwrap()
    );
    let router = site.router.clone();
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    assert_eq!(status(&site).await["online"], false);
    let mut events = site
        .request("GET", "/api/message/stream", "session", "", "")
        .await
        .into_body()
        .into_data_stream();
    events.next().await.unwrap().unwrap();
    let mut first = connect(&format!("{url}{KEY}")).await;
    let update = timeout(Duration::from_secs(1), events.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(update.starts_with(b"data:"));
    assert!(!std::str::from_utf8(&update).unwrap().contains(KEY));
    timeout(Duration::from_secs(2), async {
        loop {
            let info = status(&site).await;
            assert_eq!(info["online"], true);
            assert!(info["connected_at"].is_number());
            if info["last_heartbeat_at"].is_number() {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let mut second = connect(&format!("{url}{KEY}")).await;
    expect_close(&mut first, 4001, "替换").await;
    assert_eq!(status(&site).await["disconnect_code"], 4001);
    assert_eq!(status(&site).await["online"], true);
    site.call("PUT", ENABLED, json!({"ids":[2,1],"enabled":false}), 400)
        .await;
    site.call("POST", "/api/channels/2/test", Value::Null, 200)
        .await;
    let frame = timeout(Duration::from_secs(2), second.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(matches!(frame, Frame::Text(_)));
    let toggle = site
        .call("PUT", ENABLED, json!({"ids":[2],"enabled":false}), 200)
        .await;
    assert_eq!(toggle["changed"], json!([2]));
    expect_close(&mut second, 4002, "停用").await;
    let info = status(&site).await;
    assert_eq!(info["online"], false);
    assert!(info["disconnected_at"].is_number());
    assert!(info["disconnect_reason"].as_str().unwrap().contains("停用"));
    site.call("PUT", ENABLED, json!({"ids":[2],"enabled":true}), 200)
        .await;
    let mut third = connect(&format!("{url}{KEY}")).await;
    let next = "a-new-client-key-for-tests-0000";
    let mut edit = socket("desk");
    edit["secret"] = json!(next);
    site.call("PUT", "/api/channels/2", edit, 200).await;
    expect_close(&mut third, 4003, "密钥").await;
    assert!(connect_async(format!("{url}{KEY}")).await.is_err());
    let mut fourth = connect(&format!("{url}{next}")).await;
    fourth.close(None).await.unwrap();
    timeout(Duration::from_secs(2), async {
        while status(&site).await["online"] == true {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let mut fifth = connect(&format!("{url}{next}")).await;
    site.call("DELETE", "/api/channels/2", Value::Null, 204)
        .await;
    expect_close(&mut fifth, 4004, "删除").await;
    assert_eq!(
        site.call("GET", CONNECTIONS, Value::Null, 200).await,
        json!([])
    );
    server.abort();
}

#[tokio::test]
async fn copied_http_channel_keeps_write_only_credentials_after_activation() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let endpoint = format!("http://{}/private-endpoint", listener.local_addr().unwrap());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let router = Router::new().route(
        "/private-endpoint",
        put(
            move |headers: axum::http::HeaderMap, Json(body): Json<Value>| async move {
                tx.send((headers, body)).unwrap();
                Json(json!({"accepted":true}))
            },
        ),
    );
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let site = Site::new(true).await;
    let original = json!({"name":"integration","kind":"webhook","enabled":true,"secret":endpoint,
        "config":{"receipt":{"path":"accepted","equals":true},"template":{"text":"$content"},
          "http":{"method":"PUT","timeout_seconds":4,
            "auth":{"kind":"bearer","token":"private-bearer"},
            "headers":[{"name":"X-API-Key","value":"private-header"}]}}});
    site.call("POST", "/api/channels", original, 201).await;
    let copy = site
        .call(
            "POST",
            "/api/channels/2/copy",
            json!({"name":"backup"}),
            201,
        )
        .await;
    assert!(!copy.to_string().contains("private"));
    site.call("PUT", ENABLED, json!({"ids":[3],"enabled":true}), 200)
        .await;
    let list = site.call("GET", "/api/channels", Value::Null, 200).await;
    assert!(!list.to_string().contains("private"));
    site.call(
        "POST",
        "/push",
        json!({"channel":"backup","content":"new"}),
        200,
    )
    .await;
    let (headers, body) = rx.try_recv().unwrap();
    assert_eq!(headers[header::AUTHORIZATION], "Bearer private-bearer");
    assert_eq!(headers["X-API-Key"], "private-header");
    assert_eq!(body, json!({"text":"new"}));
    server.abort();
}
