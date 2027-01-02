use super::*;
use api::backup::Envelope;
use store::backup::Snapshot;
use tokio::time::{Duration, timeout};

const PASSWORD: &str = "demo-only-long-passphrase";
const EXPORT: &str = "/api/backup/export";
const PREVIEW: &str = "/api/backup/preview";
const IMPORT: &str = "/api/backup/import";

async fn export(site: &Site) -> Value {
    site.call("POST", EXPORT, json!({"passphrase":PASSWORD}), 200)
        .await
}

fn payload(backup: &Value) -> Value {
    json!({"passphrase":PASSWORD,"backup":backup})
}

#[tokio::test]
async fn backup_round_trip_remaps_groups_rotates_keys_and_keeps_delivery_credentials() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let url = format!(
        "http://{}/private-hook-path",
        listener.local_addr().unwrap()
    );
    let (tx, mut rx) = tokio::sync::mpsc::channel(4);
    let listener_app = Router::new().route(
        "/private-hook-path",
        post(
            move |headers: axum::http::HeaderMap, Json(doc): Json<Value>| async move {
                tx.send((headers, doc)).await.unwrap();
                Json(json!({"ok":true}))
            },
        ),
    );
    let server = tokio::spawn(async move { axum::serve(listener, listener_app).await.unwrap() });
    let source = Site::new(true).await;
    source.call("POST","/api/channels",json!({
        "kind":"webhook","name":"destination","secret":url,"enabled":true,
        "config":{"template":{"user":"$to","text":"$content"},
            "http":{"auth":{"kind":"bearer","token":"delivery-secret"},"headers":[{"name":"X-Example","value":"header-password"}]}}
    }),201).await;
    let legacy = source
        .call("POST", "/api/channels/2/token", Value::Null, 200)
        .await;
    let members = json!([{"id":2,"to":"user-b"},{"id":1},{"id":2,"to":"user-a"}]);
    source
        .call(
            "POST",
            "/api/channels",
            json!({"kind":"group","name":"team","enabled":true,"members":members}),
            201,
        )
        .await;
    let mut hook = json!({"name":"fixed","enabled":true,"channel_id":3,
        "fields":{"text":{"path":"msg","default":"missing"}},"template":{"content":"$text"}});
    let original = source
        .call("POST", "/api/webhooks", hook.clone(), 201)
        .await;
    hook["name"] = json!("dynamic");
    hook["channel_id"] = Value::Null;
    source.call("POST", "/api/webhooks", hook, 201).await;
    source
        .call(
            "POST",
            "/api/templates",
            json!({"name":"notice","template":{"content":"Release $version"}}),
            201,
        )
        .await;
    source
        .call(
            "POST",
            "/push",
            json!({"content":"private-archived-message"}),
            200,
        )
        .await;
    source
        .call("PUT", "/api/channels/3/default", Value::Null, 204)
        .await;
    let backup = export(&source).await;
    let outbound = backup.to_string();
    for secret in [
        PASSWORD,
        "private-hook-path",
        "delivery-secret",
        "header-password",
        "user-b",
        "private-archived-message",
    ] {
        assert!(!outbound.contains(secret));
    }
    assert_eq!(backup["header"]["version"], 1);
    assert_eq!(backup["header"]["iterations"], 600000);
    let envelope: Envelope = serde_json::from_value(backup.clone()).unwrap();
    let (decoded, _) = tokio::task::spawn_blocking(move || envelope.open(PASSWORD))
        .await
        .unwrap()
        .unwrap();
    let clear = serde_json::to_string(&decoded).unwrap();
    for hidden in [
        PUSH,
        ADMIN,
        "private-archived-message",
        "token_hash",
        "key_hash",
        "push_token",
        original["key"].as_str().unwrap(),
        legacy["token"].as_str().unwrap(),
        &auth::digest(PUSH),
    ] {
        assert!(!clear.contains(hidden));
    }
    for expected in [
        "private-hook-path",
        "delivery-secret",
        "header-password",
        "user-b",
    ] {
        assert!(clear.contains(expected));
    }

    let target = Site::new(true).await;
    target
        .call(
            "POST",
            "/api/channels",
            json!({"name":"local","kind":"websocket","enabled":true,
        "secret":"existing-local-socket-credential"}),
            201,
        )
        .await;
    let request = payload(&backup);
    let dry = target.call("POST", PREVIEW, request.clone(), 200).await;
    assert_eq!(dry["imported"], false);
    assert_eq!(dry["summary"]["follows_default"], json!(["dynamic"]));
    assert_eq!(dry["summary"]["conflicts"], json!([]));
    assert_eq!(dry["keys"], json!([]));
    assert_eq!(
        target
            .call("GET", "/api/channels", Value::Null, 200)
            .await
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        target.call("GET", "/api/webhooks", Value::Null, 200).await,
        json!([])
    );
    assert_eq!(
        target.call("GET", "/api/templates", Value::Null, 200).await,
        json!([])
    );
    assert!(rx.try_recv().is_err());
    target.call("POST", IMPORT, request.clone(), 400).await;
    let mut import = request.clone();
    import["confirm"] = dry["confirmation"].clone();
    target
        .call("PUT", "/api/channels/2/default", Value::Null, 204)
        .await;
    target.call("POST", IMPORT, import.clone(), 409).await;
    target
        .call("PUT", "/api/channels/1/default", Value::Null, 204)
        .await;
    let done = target.call("POST", IMPORT, import.clone(), 200).await;
    assert_eq!(done["imported"], true);
    assert_eq!(done["keys"].as_array().unwrap().len(), 2);
    assert_ne!(done["keys"][0]["key"], original["key"]);
    let channels = target.call("GET", "/api/channels", Value::Null, 200).await;
    for secret in [
        PASSWORD,
        "private-hook-path",
        "delivery-secret",
        "header-password",
    ] {
        for value in [&dry, &done, &channels] {
            assert!(!value.to_string().contains(secret));
        }
    }
    assert_eq!(channels[0]["is_default"], true);
    assert_eq!(channels[2]["has_token"], false);
    // A preview rolls back the rows. PostgreSQL sequences can still advance.
    let destination = channels[2]["id"].as_i64().unwrap();
    let team = channels[3]["id"].as_i64().unwrap();
    assert_eq!(channels[2]["name"], "destination");
    assert_eq!(channels[3]["name"], "team");
    assert_eq!(
        channels[3]["members"],
        json!([{"id":destination,"to":"user-b"},{"id":1,"to":""},{"id":destination,"to":"user-a"}])
    );
    let hooks = target.call("GET", "/api/webhooks", Value::Null, 200).await;
    assert_eq!(hooks[1]["channel_id"], team);
    assert_eq!(hooks[0]["channel_id"], Value::Null);
    assert!(
        !hooks
            .to_string()
            .contains(done["keys"][0]["key"].as_str().unwrap())
    );
    assert_eq!(
        target.call("GET", "/api/templates", Value::Null, 200).await[0]["variables"],
        json!(["version"])
    );
    assert_eq!(target.list().await["total"], 0);
    assert!(rx.try_recv().is_err());
    let path = |key: &Value| format!("/webhook/{}", key.as_str().unwrap());
    target
        .call("POST", &path(&original["key"]), json!({"msg":"old"}), 404)
        .await;
    target
        .call(
            "POST",
            &path(&done["keys"][1]["key"]),
            json!({"msg":"default"}),
            200,
        )
        .await;
    assert_eq!(target.list().await["items"][0]["channel_id"], 1);
    target
        .call(
            "POST",
            &path(&done["keys"][0]["key"]),
            json!({"msg":"restored"}),
            200,
        )
        .await;
    let mut users = vec![];
    for _ in 0..2 {
        let (headers, doc) = timeout(Duration::from_secs(3), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(headers["authorization"], "Bearer delivery-secret");
        assert_eq!(headers["x-example"], "header-password");
        assert_eq!(doc["text"], "restored");
        users.push(doc["user"].as_str().unwrap().to_owned());
    }
    users.sort();
    assert_eq!(users, ["user-a", "user-b"]);
    let conflict = target.call("POST", PREVIEW, request, 200).await;
    assert_eq!(
        conflict["summary"]["conflicts"].as_array().unwrap().len(),
        5
    );
    assert!(conflict["confirmation"].is_null());
    target.call("POST", IMPORT, import, 409).await;
    assert_eq!(
        target.call("GET", "/api/channels", Value::Null, 200).await,
        channels
    );
    server.abort();
    let _ = server.await;
}

#[tokio::test]
async fn backup_rejects_wrong_password_tampering_and_unknown_parameters() {
    let site = Site::new(false).await;
    for path in [EXPORT, PREVIEW, IMPORT] {
        let req = site
            .request("POST", path, PUSH, "application/json", "{}")
            .await;
        assert_eq!(req.status(), 401);
        let invalid = site
            .call(
                "POST",
                path,
                json!({"passphrase":[PASSWORD],"backup":PASSWORD}),
                400,
            )
            .await;
        assert!(!invalid.to_string().contains(PASSWORD));
    }
    site.call("POST", EXPORT, json!({"passphrase":"short"}), 400)
        .await;
    site.call("POST", EXPORT, json!({"passphrase":"a".repeat(1025)}), 400)
        .await;
    let backup = export(&site).await;
    let other = export(&site).await;
    for field in ["salt", "nonce"] {
        assert_ne!(backup["header"][field], other["header"][field]);
    }
    assert_ne!(backup["ciphertext"], other["ciphertext"]);
    let wrong = site
        .call(
            "POST",
            PREVIEW,
            json!({"backup":backup,"passphrase":"wrong-password"}),
            400,
        )
        .await;
    let mut corrupt = backup.clone();
    let ciphertext = corrupt["ciphertext"].as_str().unwrap();
    let head = if ciphertext.starts_with('A') {
        "B"
    } else {
        "A"
    };
    corrupt["ciphertext"] = json!(head.to_owned() + &ciphertext[1..]);
    let tampered = site.call("POST", PREVIEW, payload(&corrupt), 400).await;
    assert_eq!(wrong, tampered);
    for (field, value) in [
        ("iterations", json!(4294967295_u32)),
        ("cipher", json!("other")),
        ("version", json!(2)),
        ("nonce", json!("bad")),
    ] {
        let mut invalid = backup.clone();
        invalid["header"][field] = value;
        site.call("POST", PREVIEW, payload(&invalid), 400).await;
    }
    let mut oversized = backup;
    oversized["ciphertext"] = json!("A".repeat(6 * 1024 * 1024));
    site.call("POST", PREVIEW, payload(&oversized), 413).await;
    assert_eq!(site.list().await["total"], 0);
}

fn snapshot(value: &Value) -> Snapshot {
    serde_json::from_value(value.clone()).unwrap()
}

#[tokio::test]
async fn invalid_references_and_channel_settings_roll_back_the_whole_merge() {
    let db = store::Db::test().await;
    let valid = json!({
        "inbox_id": 8,
        "channels": [
            {"id":13,"kind":"websocket","name":"bot","enabled":true,"note":"","secret":"dummy-websocket-credential",
             "signing_key":"","target":"","config":{},"members":[]},
            {"id":17,"kind":"group","name":"all","enabled":true,"note":"","secret":"","signing_key":"",
             "target":"","config":{},"members":[{"id":13,"to":"oncall"},{"id":8}]}
        ],
        "webhooks":[
            {"name":"one","enabled":true,"channel_id":17,"fields":{},"template":{"content":"one"}},
            {"name":"two","enabled":true,"channel_id":13,"fields":{},"template":{"content":"two"}}
        ],
        "templates":[{"name":"message","template":{"content":"$name"}}]
    });
    let preview = db
        .restore_config(snapshot(&valid), "file".into(), None, false)
        .await
        .unwrap();
    let confirmation = serde_json::to_value(preview).unwrap()["confirmation"]
        .as_str()
        .unwrap()
        .to_owned();
    for (pointer, bad) in [
        ("/channels/1/members/1/id", json!(1)),
        ("/channels/1/members/1/id", json!(17)),
        ("/channels/1/id", json!(13)),
        ("/channels/1/name", json!("bot")),
        ("/channels/0/secret", json!("short")),
        ("/webhooks/1/channel_id", json!(2)),
        ("/webhooks/1/fields", json!({"x":"alerts.#(missing)"})),
        (
            "/templates/0/template",
            json!({"content":"hi","channel":"wrong"}),
        ),
    ] {
        let mut broken = valid.clone();
        *broken.pointer_mut(pointer).unwrap() = bad;
        for confirm in [None, Some(confirmation.clone())] {
            let result = db
                .restore_config(snapshot(&broken), "file".into(), confirm, false)
                .await;
            assert!(result.is_err(), "{pointer}");
            assert_eq!(db.channels().await.unwrap().len(), 1);
            assert!(db.hooks().await.unwrap().is_empty());
            assert!(db.templates().await.unwrap().is_empty());
        }
    }
    let mut local = valid.clone();
    local["channels"][0]["kind"] = json!("webhook");
    local["channels"][0]["secret"] = json!("http://127.0.0.1/receiver");
    assert!(
        db.restore_config(snapshot(&local), "file".into(), None, false)
            .await
            .is_err()
    );
    assert!(
        db.restore_config(snapshot(&local), "file".into(), None, true)
            .await
            .is_ok()
    );
    assert_eq!(db.channels().await.unwrap().len(), 1);
    db.restore_config(snapshot(&valid), "file".into(), Some(confirmation), false)
        .await
        .unwrap();
    assert_eq!(db.channels().await.unwrap().len(), 3);
    assert_eq!(db.hooks().await.unwrap().len(), 2);
    assert_eq!(db.templates().await.unwrap().len(), 1);
}

#[tokio::test]
async fn backups_can_exceed_normal_api_request_limits_without_changing_push_limits() {
    let site = Site::new(false).await;
    for i in 0..6 {
        site.call(
            "POST",
            "/api/templates",
            json!({
                "name":format!("template-{i}"),"template":{"content":"z".repeat(12000)}
            }),
            201,
        )
        .await;
    }
    let backup = export(&site).await;
    assert!(backup.to_string().len() > 65536);
    let target = Site::new(false).await;
    let preview = target.call("POST", PREVIEW, payload(&backup), 200).await;
    assert_eq!(preview["summary"]["templates"].as_array().unwrap().len(), 6);
    assert_eq!(
        target.call("GET", "/api/templates", Value::Null, 200).await,
        json!([])
    );
    target
        .call("POST", "/push", json!({"content":"x".repeat(70000)}), 413)
        .await;
}

#[tokio::test]
async fn a_rule_with_an_unavailable_destination_is_restored_disabled_after_warning() {
    let db = store::Db::test().await;
    let package = json!({
        "inbox_id":1,
        "channels":[{"id":7,"name":"maintenance","kind":"websocket","enabled":false,
            "secret":"dummy-websocket-credential","signing_key":"","note":"","target":"","config":{},"members":[]}],
        "webhooks":[{"name":"old","channel_id":7,"enabled":true,"fields":{},"template":{"content":"alert"}}],
        "templates":[]
    });
    let preview = json!(
        db.restore_config(snapshot(&package), "file".into(), None, false)
            .await
            .unwrap()
    );
    assert_eq!(preview["summary"]["disabled_hooks"], json!(["old"]));
    assert!(db.hooks().await.unwrap().is_empty());
    let confirm = preview["confirmation"].as_str().unwrap().to_owned();
    let result = json!(
        db.restore_config(snapshot(&package), "file".into(), Some(confirm), false)
            .await
            .unwrap()
    );
    assert_eq!(result["summary"]["disabled_hooks"], json!(["old"]));
    assert!(!db.hooks().await.unwrap()[0].hook.enabled);
    assert!(
        db.hook(result["keys"][0]["key"].as_str().unwrap().to_owned())
            .await
            .is_err()
    );
}
