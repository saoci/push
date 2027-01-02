//! Exercise the production administrator router, database, resolver, PowerDNS
//! adapter, and delivery workers against a stateful loopback-only API.
use super::*;
use std::{
    collections::{BTreeSet, VecDeque},
    fs,
    sync::Mutex,
    time::Duration,
};
use tokio::{
    sync::Notify,
    time::{sleep, timeout},
};

const SECRET: &str = "test-powerdns-secret";
const TXT: &str = "protected-dns-verification-value";
const ACCOUNTS: &str = "/api/dns/accounts";
const VERIFY: &str = "/api/dns/accounts/verify";
const ACCOUNT: &str = "/api/dns/accounts/1";
const SYNC: &str = "/api/dns/accounts/1/sync";
const ZONE: &str = "/api/dns/zones/1";
const RECORDS: &str = "/api/dns/zones/1/records";
const CHANGE: &str = "/api/dns/zones/1/changes";
const HISTORY: &str = "/api/dns/changes";
const ROOT: &str = "/api/v1/servers/localhost/zones";
const DOMAIN: &str = "example.org.";

pub(super) fn registry_dates(
    name: &str,
) -> futures_util::future::BoxFuture<'_, Result<(Option<i64>, Option<i64>)>> {
    Box::pin(async move {
        match name {
            "dates.example" => Ok((Some(1577836800), Some(1893456000))),
            _ => Err(invalid("注册局未公开注册或到期时间")),
        }
    })
}

#[derive(Default)]
struct Remote {
    calls: usize,
    writes: usize,
    zones: Vec<Value>,
    sets: Vec<Value>,
    rejected: bool,
    // Whether to perform the mutation and which HTTP code to return.
    replies: VecDeque<(bool, u16)>,
    block: Option<Arc<Notify>>,
    concurrent_value: Option<String>,
}

struct Server {
    endpoint: String,
    remote: Arc<Mutex<Remote>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Server {
    async fn new() -> Self {
        let remote = Arc::new(Mutex::new(Remote {
            zones: vec![json!({"id":DOMAIN,"name":DOMAIN})],
            sets: vec![
                json!({"name":"www.example.org.","type":"A","ttl":300,"comments":[],
                "records":[{"content":"192.0.2.1","disabled":false}]}),
            ],
            ..Remote::default()
        }));
        let state = remote.clone();
        let api = Router::new().fallback(move |req: Request| {
            let state = state.clone();
            async move {
                let (head, body) = req.into_parts();
                let bytes = to_bytes(body, 1024 * 1024).await.unwrap();
                let path = head.uri.path();
                let (pause, code) = {
                    let mut r = state.lock().unwrap();
                    r.calls += 1;
                    if r.rejected || head.headers["x-api-key"] != SECRET {
                        return (StatusCode::UNAUTHORIZED, SECRET).into_response();
                    }
                    if path == ROOT && head.method == Method::GET {
                        return Json(&r.zones).into_response();
                    }
                    if path != format!("{ROOT}/{DOMAIN}") {
                        return StatusCode::NOT_FOUND.into_response();
                    }
                    if head.method == Method::GET {
                        return Json(json!({"kind":"Native","name":DOMAIN,"rrsets":r.sets}))
                            .into_response();
                    }
                    assert_eq!(head.method, Method::PATCH);
                    let patch: Value = serde_json::from_slice(&bytes).unwrap();
                    r.writes += 1;
                    let (apply, code) = r.replies.pop_front().unwrap_or((true, 204));
                    if apply {
                        for set in patch["rrsets"].as_array().unwrap() {
                            r.sets
                                .retain(|s| s["name"] != set["name"] || s["type"] != set["type"]);
                            if set["changetype"] == "REPLACE" {
                                r.sets.push(set.clone());
                            } else {
                                assert_eq!(set["changetype"], "DELETE");
                            }
                        }
                    }
                    if let Some(value) = r.concurrent_value.take() {
                        r.sets[0]["records"][0]["content"] = json!(value);
                    }
                    (r.block.take(), code)
                };
                if let Some(gate) = pause {
                    gate.notified().await;
                }
                let code = StatusCode::from_u16(code).unwrap();
                if code == StatusCode::NO_CONTENT {
                    code.into_response()
                } else {
                    (code, SECRET).into_response()
                }
            }
        });
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, api).await.unwrap() });
        Self {
            endpoint,
            remote,
            task,
        }
    }

    fn input(&self) -> Value {
        json!({"name":"Primary","provider":"powerdns","config":{"endpoint":self.endpoint,
            "api_key":SECRET},"notify":false,"watch":true})
    }

    fn writes(&self) -> usize {
        self.remote.lock().unwrap().writes
    }
}

async fn get(site: &Site, path: &str) -> Value {
    site.call("GET", path, Value::Null, 200).await
}

fn create(name: &str, kind: &str, value: &str) -> Value {
    json!({"action":"create","record":{"name":name,"type":kind,"value":value,"ttl":300}})
}

fn mutation(version: &Value, changes: Vec<Value>) -> Value {
    json!({"version":version["version"],"changes":changes})
}

async fn setup() -> (Site, Server, Value) {
    let site = Site::new(true).await;
    let server = Server::new().await;
    site.call("POST", ACCOUNTS, server.input(), 201).await;
    let records = get(&site, RECORDS).await;
    assert_eq!(records["records"][0]["name"], "www");
    assert_eq!(records["min_ttl"], 1);
    assert_eq!(records["account_id"], 1);
    assert_eq!(records["account_revision"], 1);
    assert_eq!(records["zone_name"], "example.org");
    assert_eq!(records["capabilities"]["key"], "powerdns");
    (site, server, records)
}

#[tokio::test]
async fn all_adapters_are_discoverable_by_the_administrator_only() {
    let site = Site::new(false).await;
    for (method, path) in [
        ("GET", "/api/dns"),
        ("POST", ACCOUNTS),
        ("POST", VERIFY),
        ("POST", SYNC),
        ("PUT", ACCOUNT),
        ("DELETE", ACCOUNT),
        ("PUT", ZONE),
        ("GET", RECORDS),
        ("POST", "/api/dns/zones/1/registration"),
        ("POST", "/api/dns/zones/registration"),
        ("PUT", "/api/dns/zones/expiry-notify"),
        ("POST", CHANGE),
        ("GET", HISTORY),
    ] {
        for token in ["", PUSH, ADMIN, "cookie"] {
            assert_eq!(
                site.request(method, path, token, "application/json", "{}")
                    .await
                    .status(),
                401
            );
        }
    }
    let index = get(&site, "/api/dns").await;
    let providers = index["providers"].as_array().unwrap();
    assert_eq!(providers.len(), 23);
    let mut keys = BTreeSet::new();
    for spec in providers {
        assert!(keys.insert(spec["key"].as_str().unwrap()));
        assert!(!spec["name"].as_str().unwrap().is_empty());
        assert!(matches!(
            spec["scope"].as_str(),
            Some("record" | "rrset" | "zone")
        ));
        assert!(!spec["types"].as_array().unwrap().is_empty());
        let fields = spec["fields"].as_array().unwrap();
        let mut names = BTreeSet::new();
        assert!(fields.iter().any(|f| f["secret"] == true));
        for f in fields {
            assert!(names.insert(f["key"].as_str().unwrap()));
            assert!(f["choices"].is_array());
        }
    }
    assert_eq!(
        keys.into_iter().collect::<Vec<_>>(),
        [
            "aliyun",
            "aliyunesa",
            "aws",
            "baidu",
            "bt",
            "cloudflare",
            "dnsla",
            "dnsmgr",
            "dnspod",
            "dynadot",
            "dynv6",
            "goedge",
            "henet",
            "huawei",
            "huoshan",
            "jdcloud",
            "namesilo",
            "powerdns",
            "qingcloud",
            "spaceship",
            "technitium",
            "tencenteo",
            "west"
        ]
    );
    assert_eq!(index["allow_local"], false);
    assert!(!site.dir.path().join("dns.key").exists());
}

#[tokio::test]
async fn verification_never_retargets_a_saved_key_or_exports_it() {
    let site = Site::new(true).await;
    let server = Server::new().await;
    let other = Server::new().await;
    let verify = json!({"provider":"powerdns","config":server.input()["config"]});
    let key_path = site.dir.path().join("dns.key");
    assert_eq!(site.call("POST", VERIFY, verify, 200).await["count"], 1);
    assert_eq!(get(&site, "/api/dns").await["accounts"], json!([]));
    assert!(!key_path.exists());
    let mut saved = site.call("POST", ACCOUNTS, server.input(), 201).await;
    assert_eq!(saved["id"], 1);
    assert_eq!(saved["revision"], 1);
    assert_eq!(saved["config"], json!({"endpoint":server.endpoint}));
    assert!(!saved.to_string().contains(SECRET));
    assert!(!get(&site, "/api/dns").await.to_string().contains(SECRET));
    assert_eq!(site.call("POST", SYNC, Value::Null, 200).await["count"], 1);
    saved["config"]["endpoint"] = json!(other.endpoint);
    let verify = json!({"id":1,"provider":"powerdns","revision":1,"config":saved["config"]});
    site.call("POST", VERIFY, verify, 400).await;
    let mut edit =
        json!({"name":"Second","revision":1,"provider":"powerdns","config":saved["config"]});
    site.call("PUT", ACCOUNT, edit.clone(), 400).await;
    assert_eq!(other.remote.lock().unwrap().calls, 0);
    edit["config"]["endpoint"] = json!(server.endpoint);
    assert_eq!(
        site.call("PUT", ACCOUNT, edit.clone(), 200).await["revision"],
        2
    );
    site.call("PUT", ACCOUNT, edit.clone(), 409).await;
    edit["revision"] = json!(2);
    edit["provider"] = json!("technitium");
    site.call("PUT", ACCOUNT, edit, 400).await;
    let key = fs::read(&key_path).unwrap();
    assert_eq!(key.len(), 32);
    fs::remove_file(&key_path).unwrap();
    let mut extra = other.input();
    extra["name"] = json!("new");
    site.call("POST", ACCOUNTS, extra.clone(), 503).await;
    site.call("GET", RECORDS, Value::Null, 503).await;
    assert!(!key_path.exists());
    assert!(
        get(&site, "/api/dns").await["accounts"][0]["error"]
            .as_str()
            .unwrap()
            .contains("dns.key")
    );
    fs::write(&key_path, [0; 32]).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&key_path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    site.call("POST", ACCOUNTS, extra, 503).await;
    assert_eq!(fs::read(&key_path).unwrap(), [0; 32]);
    fs::write(key_path, key).unwrap();
    get(&site, RECORDS).await;
    let passphrase = "gateway-backup-test-only";
    let envelope: api::backup::Envelope = serde_json::from_value(
        site.call(
            "POST",
            "/api/backup/export",
            json!({"passphrase":passphrase}),
            200,
        )
        .await,
    )
    .unwrap();
    let (snapshot, _) = tokio::task::spawn_blocking(move || envelope.open(passphrase))
        .await
        .unwrap()
        .unwrap();
    let text = serde_json::to_string(&snapshot).unwrap();
    for private in [
        SECRET,
        &server.endpoint,
        DOMAIN,
        "dns_accounts",
        "dns_records",
    ] {
        assert!(!text.contains(private));
    }
    site.call("DELETE", ACCOUNT, json!({"revision":1}), 409)
        .await;
    site.call("DELETE", ACCOUNT, json!({"revision":2}), 204)
        .await;
    assert_eq!(get(&site, "/api/dns").await["zones"], json!([]));
    assert_eq!(server.writes(), 0);
}

#[tokio::test]
async fn private_endpoints_are_opt_in_and_bad_requests_never_echo_credentials() {
    let server = Server::new().await;
    let denied = Site::new(false).await;
    denied.call("POST", ACCOUNTS, server.input(), 400).await;
    let site = Site::new(true).await;
    for url in [
        "ftp://example.org",
        "https://user:pw@example.org",
        "https://example.org?a=1",
        "https://example.org/#hash",
        "http://192.0.2.10",
        "https://127.0.0.1\\@example.org",
    ] {
        let mut input = server.input();
        input["config"]["endpoint"] = json!(url);
        site.call("POST", ACCOUNTS, input, 400).await;
    }
    let mut input = server.input();
    input["config"]["unexpected"] = json!(SECRET);
    site.call("POST", ACCOUNTS, input, 400).await;
    let mut input = server.input();
    input["notify"] = json!(SECRET);
    let err = site.call("POST", ACCOUNTS, input, 400).await;
    assert!(!err.to_string().contains(SECRET));
    assert_eq!(server.remote.lock().unwrap().calls, 0);
    server.remote.lock().unwrap().rejected = true;
    let err = site.call("POST", ACCOUNTS, server.input(), 502).await;
    assert!(!err.to_string().contains(SECRET));
    assert_eq!(get(&site, "/api/dns").await["accounts"], json!([]));
}

#[tokio::test]
async fn stale_inputs_and_invalid_batches_do_not_write_or_drop_domains() {
    let (site, server, first) = setup().await;
    let edit = create("api", "A", "192.0.2.8");
    let wrong = create("bad", "AAAA", "192.0.2.9");
    site.call(
        "POST",
        CHANGE,
        mutation(&first, vec![edit.clone(), wrong]),
        400,
    )
    .await;
    site.call(
        "POST",
        CHANGE,
        mutation(&first, vec![edit.clone(); 51]),
        400,
    )
    .await;
    site.call(
        "POST",
        CHANGE,
        mutation(&first, vec![edit.clone(), edit.clone()]),
        400,
    )
    .await;
    site.call(
        "POST",
        CHANGE,
        mutation(&first, vec![json!({"action":"delete","id":"unknown"})]),
        409,
    )
    .await;
    // Upstream drift is discovered during preflight, before a PATCH.
    server.remote.lock().unwrap().sets[0]["ttl"] = json!(3600);
    site.call("POST", CHANGE, mutation(&first, vec![edit.clone()]), 409)
        .await;
    let changed = get(&site, RECORDS).await;
    assert_ne!(first["version"], changed["version"]);
    assert_eq!(changed["records"][0]["ttl"], 3600);
    site.call("PUT", ZONE, json!({"revision":1,"group":"生产"}), 204)
        .await;
    site.call("PUT", ZONE, json!({"revision":1,"group":"旧分组"}), 409)
        .await;
    site.call("POST", SYNC, Value::Null, 200).await;
    server
        .remote
        .lock()
        .unwrap()
        .zones
        .push(json!({"id":DOMAIN,"name":DOMAIN}));
    site.call("POST", SYNC, Value::Null, 502).await;
    let index = get(&site, "/api/dns").await;
    assert_eq!(index["zones"][0]["group"], "生产");
    assert_eq!(index["zones"][0]["count"], 1);
    assert!(!index["zones"][0]["synced_at"].is_null());
    server.remote.lock().unwrap().zones.pop();
    let mut input = server.input();
    input["revision"] = json!(1);
    site.call("PUT", ACCOUNT, input, 200).await;
    site.call("POST", CHANGE, mutation(&changed, vec![edit]), 409)
        .await;
    assert_eq!(server.writes(), 0);
    let events = get(&site, HISTORY).await;
    assert_eq!(
        events["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["action"] == "external")
            .count(),
        1
    );
}

#[tokio::test]
async fn same_name_in_two_accounts_does_not_share_groups_versions_or_snapshots() {
    let (site, server, first) = setup().await;
    let second = Server::new().await;
    let mut input = second.input();
    input["name"] = json!("Other");
    site.call("POST", ACCOUNTS, input, 201).await;
    let other = get(&site, "/api/dns/zones/2/records").await;
    assert_ne!(first["version"], other["version"]);
    site.call(
        "POST",
        CHANGE,
        mutation(&other, vec![create("other", "A", "192.0.2.10")]),
        409,
    )
    .await;
    site.call("PUT", ZONE, json!({"revision":1,"group":"test"}), 204)
        .await;
    let index = get(&site, "/api/dns").await;
    assert_eq!(index["zones"][0]["group"], "test");
    assert_eq!(index["zones"][1]["group"], "");
    server.remote.lock().unwrap().zones.clear();
    site.call("POST", SYNC, Value::Null, 200).await;
    site.call("GET", RECORDS, Value::Null, 404).await;
    assert_eq!(get(&site, "/api/dns").await["zones"][0]["id"], 2);
    assert_eq!(server.writes() + second.writes(), 0);
}

#[tokio::test]
async fn enabling_watch_starts_a_fresh_baseline_and_keeps_the_offline_cache() {
    let (site, server, original) = setup().await;
    let mut account = server.input();
    account["watch"] = json!(false);
    account["revision"] = json!(1);
    site.call("PUT", ACCOUNT, account.clone(), 200).await;
    server.remote.lock().unwrap().sets[0]["records"][0]["content"] = json!("192.0.2.2");
    account["watch"] = json!(true);
    account["revision"] = json!(2);
    site.call("PUT", ACCOUNT, account.clone(), 200).await;

    // A failed first poll may show the last known data but must not use it
    // as the origin for external changes that happened before monitoring.
    server.remote.lock().unwrap().rejected = true;
    let offline = get(&site, RECORDS).await;
    assert_eq!(offline["stale"], true);
    assert_eq!(offline["records"], original["records"]);
    server.remote.lock().unwrap().rejected = false;
    assert_eq!(
        get(&site, RECORDS).await["records"][0]["value"],
        "192.0.2.2"
    );
    let history = get(&site, HISTORY).await;
    assert!(
        !history["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["action"] == "external")
    );

    // An ordinary edit of the account must not restart an existing watch.
    server.remote.lock().unwrap().sets[0]["records"][0]["content"] = json!("192.0.2.3");
    account["name"] = json!("renamed");
    account["revision"] = json!(3);
    site.call("PUT", ACCOUNT, account, 200).await;
    get(&site, RECORDS).await;
    let history = get(&site, HISTORY).await;
    let item = &history["items"][0];
    assert_eq!(item["action"], "external");
    assert_eq!(item["details"][0]["before"]["value"], "192.0.2.2");
    assert_eq!(item["details"][0]["after"]["value"], "192.0.2.3");
    assert_eq!(server.writes(), 0);
}

#[tokio::test]
async fn auth_failure_uses_a_read_only_cache_and_generates_one_event_until_recovery() {
    let (site, server, current) = setup().await;
    server.remote.lock().unwrap().rejected = true;
    let stale = get(&site, RECORDS).await;
    assert_eq!(stale["stale"], true);
    assert_eq!(stale["version"], "");
    assert_eq!(stale["records"], current["records"]);
    assert!(!stale.to_string().contains(SECRET));
    get(&site, RECORDS).await;
    site.call(
        "POST",
        CHANGE,
        mutation(&current, vec![create("api", "A", "192.0.2.2")]),
        502,
    )
    .await;
    assert_eq!(server.writes(), 0);
    let history = get(&site, "/api/dns/changes?status=failed").await;
    assert_eq!(history["total"], 1);
    assert_eq!(history["items"][0]["action"], "verify");
    assert!(!history.to_string().contains(SECRET));
    server.remote.lock().unwrap().rejected = false;
    assert_eq!(get(&site, RECORDS).await["stale"], false);
    assert_eq!(get(&site, "/api/dns").await["accounts"][0]["error"], "");
}

#[tokio::test]
async fn fresh_record_edits_toggle_clone_and_delete_preserve_siblings() {
    let (site, server, first) = setup().await;
    let mut address = first["records"][0].clone();
    address["value"] = json!("192.0.2.2");
    let edits = vec![
        json!({"action":"update","record":address}),
        create("copy", "AAAA", "2001:db8::3"),
    ];
    let report = site
        .call("POST", CHANGE, mutation(&first, edits), 200)
        .await;
    assert_eq!(report["status"], "success");
    assert_eq!(report["completed"], 2);
    let current = get(&site, RECORDS).await;
    assert_eq!(current["records"].as_array().unwrap().len(), 2);
    let mut toggle = current["records"][0].clone();
    toggle["enabled"] = json!(false);
    let result = site
        .call(
            "POST",
            CHANGE,
            mutation(&current, vec![json!({"action":"update","record":toggle})]),
            200,
        )
        .await;
    assert_eq!(result["status"], "success");
    let current = get(&site, RECORDS).await;
    let rows = current["records"].as_array().unwrap();
    assert_eq!(rows[1]["enabled"], false);
    assert_eq!(rows[0]["value"], "2001:db8::3");
    let delete = vec![json!({"action":"delete","id":rows[1]["id"]})];
    let result = site
        .call("POST", CHANGE, mutation(&current, delete), 200)
        .await;
    assert_eq!(result["status"], "success");
    assert_eq!(get(&site, RECORDS).await["records"], json!([rows[0]]));
    assert_eq!(server.writes(), 4);
    assert!(!get(&site, HISTORY).await.to_string().contains("external"));
}

#[tokio::test]
async fn concurrent_requests_using_the_same_version_only_mutate_once() {
    let (site, server, first) = setup().await;
    let body = mutation(&first, vec![create("new", "A", "192.0.2.2")]).to_string();
    let (one, two) = tokio::join!(
        site.request("POST", CHANGE, "session", "application/json", &body),
        site.request("POST", CHANGE, "session", "application/json", &body),
    );
    let mut codes = [one.status().as_u16(), two.status().as_u16()];
    codes.sort_unstable();
    assert_eq!(codes, [200, 409]);
    assert_eq!(server.writes(), 1);
}

#[tokio::test]
async fn disconnect_during_patch_does_not_abandon_the_write_or_hold_a_transaction() {
    let (site, server, first) = setup().await;
    let gate = Arc::new(Notify::new());
    server.remote.lock().unwrap().block = Some(gate.clone());
    let site = Arc::new(site);
    let source = site.clone();
    let request = tokio::spawn(async move {
        source
            .call(
                "POST",
                CHANGE,
                mutation(&first, vec![create("new", "A", "192.0.2.3")]),
                200,
            )
            .await
    });
    timeout(Duration::from_secs(5), async {
        while server.writes() == 0 {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    request.abort();
    let _ = request.await;
    timeout(Duration::from_secs(2), site.db.run(async |_| Ok(())))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(get(&site, HISTORY).await["items"][0]["status"], "pending");
    gate.notify_one();
    assert_eq!(get(&site, RECORDS).await["records"][1]["name"], "new");
    assert_eq!(get(&site, HISTORY).await["items"][0]["status"], "success");
    assert_eq!(server.writes(), 1);
}

#[tokio::test]
async fn unconfirmed_batch_does_not_swallow_an_unrelated_concurrent_update() {
    let (site, server, first) = setup().await;
    server.remote.lock().unwrap().concurrent_value = Some("192.0.2.17".into());
    let ops = vec![
        create("api", "A", "192.0.2.8"),
        create("mail", "A", "192.0.2.9"),
    ];
    let report = site.call("POST", CHANGE, mutation(&first, ops), 200).await;
    assert_eq!(report["status"], "unknown");
    assert_eq!(server.writes(), 1);
    get(&site, RECORDS).await;
    let items = get(&site, HISTORY).await;
    assert_eq!(items["items"][0]["action"], "external");
    assert!(
        items["items"][0]["details"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["before"]["name"] == "www" && d["after"]["value"] == "192.0.2.17")
    );
    get(&site, RECORDS).await;
    assert_eq!(items["total"], get(&site, HISTORY).await["total"]);
}

#[tokio::test]
async fn unknown_writes_are_read_back_once_confirmed_or_stopped_without_replay() {
    let (site, server, first) = setup().await;
    server.remote.lock().unwrap().replies =
        VecDeque::from([(true, 504), (false, 422), (false, 503), (false, 204)]);
    let edits = vec![
        create("a", "A", "192.0.2.2"),
        create("b", "A", "192.0.2.3"),
        create("c", "A", "192.0.2.4"),
    ];
    let result = site
        .call("POST", CHANGE, mutation(&first, edits.clone()), 200)
        .await;
    assert_eq!(result["status"], "partial");
    assert_eq!(result["completed"], 1);
    assert_eq!(result["total"], 3);
    assert!(!result.to_string().contains(SECRET));
    assert_eq!(server.writes(), 2);
    let latest = get(&site, RECORDS).await;
    assert_eq!(latest["records"][1]["name"], "a");
    for (i, edit) in edits.iter().enumerate().skip(1) {
        let report = site
            .call("POST", CHANGE, mutation(&latest, vec![edit.clone()]), 200)
            .await;
        assert_eq!(report["status"], "unknown");
        assert_eq!(report["completed"], 0);
        assert_eq!(server.writes(), 2 + i);
    }
    assert_eq!(
        get(&site, "/api/dns/changes?status=unknown").await["total"],
        2
    );
}

#[tokio::test]
async fn one_redacted_inbox_message_for_a_batch_and_one_for_a_later_external_change() {
    let site = Site::new(true).await;
    let server = Server::new().await;
    let mut input = server.input();
    input["notify"] = json!(true);
    input["channel_id"] = json!(1);
    site.call("POST", ACCOUNTS, input, 201).await;
    let first = get(&site, RECORDS).await;
    assert_eq!(site.list().await["total"], 0);
    let ops = vec![
        create("www2", "A", "192.0.2.33"),
        create("_acme-challenge", "TXT", TXT),
    ];
    let report = site.call("POST", CHANGE, mutation(&first, ops), 200).await;
    assert_eq!(report["status"], "success");
    assert_eq!(report["completed"], 2);
    let refreshed = get(&site, RECORDS).await;
    assert_eq!(refreshed["records"][2]["value"], TXT);
    let (secret, snapshot) = site
        .db
        .read(async |tx| {
            Ok((
                store::dns::account(tx, 1).await?.secret,
                store::dns::snapshot(tx, 1).await?.unwrap(),
            ))
        })
        .await
        .unwrap();
    for buf in [secret, snapshot] {
        for private in [TXT, SECRET] {
            assert!(!buf.windows(private.len()).any(|s| s == private.as_bytes()));
        }
    }
    server.remote.lock().unwrap().sets[0]["records"][0]["content"] = json!("192.0.2.88");
    get(&site, RECORDS).await;
    get(&site, RECORDS).await;
    let events = timeout(Duration::from_secs(12), async {
        loop {
            let events = get(&site, HISTORY).await;
            if events["items"][0]["notification"] == "success"
                && events["items"][1]["notification"] == "success"
            {
                break events;
            }
            sleep(Duration::from_millis(80)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(events["total"], 3);
    assert_eq!(events["items"][0]["action"], "external");
    assert_eq!(
        events["items"][0]["details"][0]["after"]["value"],
        "192.0.2.88"
    );
    assert_eq!(events["items"][1]["action"], "batch");
    assert_eq!(events["items"][1]["details"][1]["after"]["value"], "已隐藏");
    let messages = site.list().await;
    assert_eq!(messages["total"], 2);
    assert!(messages.to_string().contains("192.0.2.33"));
    assert_eq!(messages["items"][0]["uuid"], events["items"][0]["batch"]);
    for public in [messages.to_string(), events.to_string()] {
        assert!(!public.contains(TXT));
        assert!(!public.contains(SECRET));
    }
}

#[tokio::test]
async fn checkpoint_write_error_stops_the_batch_and_releases_one_uncertain_notice() {
    let site = Site::new(true).await;
    let server = Server::new().await;
    let mut input = server.input();
    input["notify"] = json!(true);
    input["channel_id"] = json!(1);
    site.call("POST", ACCOUNTS, input, 201).await;
    let first = get(&site, RECORDS).await;
    // The isolated schema allows the preflight snapshot, but rejects its
    // replacement as soon as a remote operation has been journaled.
    site.db
        .run(async |tx| {
            tx.batch_execute(
                "CREATE FUNCTION reject_checkpoint() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN
          IF EXISTS (SELECT 1 FROM dns_changes WHERE status='pending') THEN
            RAISE EXCEPTION 'checkpoint rejected';
          END IF;
          RETURN NEW;
        END;
        $$;
        CREATE TRIGGER reject_checkpoint_before_update BEFORE UPDATE ON dns_records
          FOR EACH ROW EXECUTE FUNCTION reject_checkpoint()",
            )
            .await?;
            Ok(())
        })
        .await
        .unwrap();
    let ops = vec![
        create("api", "A", "192.0.2.4"),
        create("stop", "A", "192.0.2.5"),
    ];
    let result = site.call("POST", CHANGE, mutation(&first, ops), 500).await;
    assert!(result["message"].as_str().unwrap().contains("无法确认"));
    assert_eq!(server.writes(), 1);
    let id = get(&site, HISTORY).await["items"][0]["id"]
        .as_i64()
        .unwrap();
    let event = timeout(Duration::from_secs(10), async {
        loop {
            let event = get(&site, HISTORY).await["items"][0].take();
            if event["notification"] == "success" {
                break event;
            }
            sleep(Duration::from_millis(70)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(event["status"], "unknown");
    assert_eq!(event["completed"], 1);
    assert_eq!(event["total"], 2);
    // Recovery may race with a previously successful commit.
    site.db
        .run(async |tx| {
            assert!(store::dns::pending(tx).await?.is_empty());
            store::dns::interrupt(tx, id, 0).await
        })
        .await
        .unwrap();
    assert_eq!(
        event["batch"],
        get(&site, HISTORY).await["items"][0]["batch"]
    );
    assert_eq!(site.list().await["total"], 1);
    assert_eq!(server.writes(), 1);
}

#[tokio::test]
async fn selective_import_keeps_scope_and_local_remarks_across_sync() {
    let site = Site::new(true).await;
    let server = Server::new().await;
    server
        .remote
        .lock()
        .unwrap()
        .zones
        .push(json!({"name":DOMAIN,"id":"sibling."}));
    let choices = site
        .call(
            "POST",
            VERIFY,
            json!({"provider":"powerdns","config":server.input()["config"]}),
            200,
        )
        .await;
    let zones = choices["zones"].as_array().unwrap();
    assert_eq!(zones.len(), 2);
    assert_ne!(zones[0]["key"], zones[1]["key"]);
    assert!(!choices.to_string().contains("sibling."));
    let mut input = server.input();
    input["import"] = json!({"only":["missing"]});
    site.call("POST", ACCOUNTS, input.clone(), 400).await;
    input["import"] = json!({"only":[zones[0]["key"]]});
    site.call("POST", ACCOUNTS, input.clone(), 201).await;
    site.call(
        "PUT",
        ZONE,
        json!({"revision":1,"group":"主站","remark":" 官网 "}),
        204,
    )
    .await;
    server
        .remote
        .lock()
        .unwrap()
        .zones
        .push(json!({"name":"new.org.","id":"new.org."}));
    assert_eq!(site.call("POST", SYNC, Value::Null, 200).await["count"], 1);
    input["revision"] = json!(1);
    input.as_object_mut().unwrap().remove("import");
    site.call("PUT", ACCOUNT, input.clone(), 200).await;
    let index = get(&site, "/api/dns").await;
    assert_eq!(index["zones"].as_array().unwrap().len(), 1);
    assert_eq!(index["zones"][0]["remark"], "官网");
    input["revision"] = json!(2);
    input["import"] = json!("all");
    site.call("PUT", ACCOUNT, input, 200).await;
    assert_eq!(
        get(&site, "/api/dns").await["zones"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
}

#[tokio::test]
async fn local_expiry_dates_require_a_valid_range_and_use_the_configured_route() {
    let site = Site::new(true).await;
    let server = Server::new().await;
    let mut input = server.input();
    input["notify"] = json!(true);
    site.call("POST", ACCOUNTS, input, 201).await;
    let mut update = json!({"revision":1,"group":"服务","expiry_notify":true});
    site.call("PUT", ZONE, update.clone(), 400).await;
    let at = crate::store::now();
    update["dates"] = json!({"registered_at":at,"expires_at":at-1});
    site.call("PUT", ZONE, update.clone(), 400).await;
    update["dates"] = json!({"registered_at":at-86400,"expires_at":at+43200});
    site.call("PUT", ZONE, update.clone(), 204).await;
    update["dates"]["expires_at"] = json!(at + 86400);
    site.call("PUT", ZONE, update, 409).await;
    let zone = &get(&site, "/api/dns").await["zones"][0];
    assert_eq!(zone["expires_at"], at + 43200);
    assert_eq!(zone["manual_dates"], true);
    assert_eq!(zone["expiry_notify"], true);
    site.db
        .run(async |tx| {
            assert!(crate::store::dns::expiry::due(tx).await?.is_empty());
            crate::store::dns::expiry::enqueue(tx, at).await
        })
        .await
        .unwrap();
    let hist = get(&site, HISTORY).await;
    assert_eq!(hist["items"][0]["action"], "expiry");
    assert_eq!(hist["items"][0]["expires_at"], at + 43200);
    assert_eq!(server.writes(), 0);
}

#[tokio::test]
async fn large_import_selections_fit_create_and_update_requests() {
    let site = Site::new(true).await;
    let server = Server::new().await;
    server.remote.lock().unwrap().zones = (0..2000)
        .map(|i| {
            let name = format!("{i}.example.org.");
            json!({"id":name,"name":name})
        })
        .collect();
    let mut input = server.input();
    let available = site
        .call(
            "POST",
            VERIFY,
            json!({"provider":"powerdns","config":input["config"]}),
            200,
        )
        .await;
    let keys: Vec<_> = available["zones"]
        .as_array()
        .unwrap()
        .iter()
        .map(|zone| &zone["key"])
        .collect();
    input["import"] = json!({"only":keys});
    assert!(input.to_string().len() > 64 * 1024);
    let created = site.call("POST", ACCOUNTS, input.clone(), 201).await;
    input["revision"] = created["revision"].clone();
    let updated = site.call("PUT", ACCOUNT, input, 200).await;
    assert_eq!(updated["selection"].as_array().unwrap().len(), 2000);
}

#[tokio::test]
async fn imports_and_selected_existing_zones_refresh_without_waiting_for_notifications() {
    const BATCH: &str = "/api/dns/zones/registration";
    async fn settled(site: &Site) -> Vec<Value> {
        timeout(Duration::from_secs(8), async {
            loop {
                let data = get(site, "/api/dns").await;
                let zones = data["zones"].as_array().unwrap();
                if zones.iter().all(|z| z["rdap_pending"] == false) {
                    return zones.clone();
                }
                sleep(Duration::from_millis(40)).await;
            }
        })
        .await
        .unwrap()
    }
    let site = Site::new(true).await;
    let server = Server::new().await;
    site.call("POST", ACCOUNTS, server.input(), 201).await;
    let original = settled(&site).await;
    assert_eq!(original[0]["rdap_error"], "注册局未公开注册或到期时间");
    let id = original[0]["id"].as_i64().unwrap();
    site.db
        .run(async |tx| {
            let zone = crate::store::dns::zone(tx, id).await?;
            crate::store::dns::expiry::save_dates(tx, &zone, None, Some(1800000000), false).await?;
            Ok(())
        })
        .await
        .unwrap();
    server
        .remote
        .lock()
        .unwrap()
        .zones
        .push(json!({"id":"dates.example.","name":"dates.example."}));
    site.call("POST", SYNC, Value::Null, 200).await;
    let zones = settled(&site).await;
    assert_eq!(zones[0]["name"], "dates.example");
    assert_eq!(zones[0]["registered_at"], 1577836800);
    assert_eq!(zones[0]["expires_at"], 1893456000);
    assert_eq!(zones[1]["rdap_error"], "");
    site.call("POST", BATCH, json!({"ids":[]}), 400).await;
    let accepted = site
        .call("POST", BATCH, json!({"ids":[id,id,9999]}), 202)
        .await;
    assert_eq!(accepted["queued"], 1);
    let refreshed = settled(&site).await;
    assert_eq!(refreshed[0], zones[0]);
    assert_eq!(refreshed[1]["expires_at"], 1800000000);
    assert_ne!(refreshed[1]["rdap_error"], "");
    assert_eq!(server.writes(), 0);
}

#[tokio::test]
async fn batch_expiry_changes_only_eligible_zones_and_can_disable_paused_reminders() {
    const PATH: &str = "/api/dns/zones/expiry-notify";
    let site = Site::new(true).await;
    let server = Server::new().await;
    server.remote.lock().unwrap().zones = (1..=3)
        .map(|id| {
            let name = format!("zone{id}.example.");
            json!({"id":name,"name":name})
        })
        .collect();
    let mut input = server.input();
    input["notify"] = json!(true);
    site.call("POST", ACCOUNTS, input.clone(), 201).await;
    let expires = crate::store::now() + 86400 * 60;
    for id in [1, 2] {
        site.call(
            "PUT",
            &format!("/api/dns/zones/{id}"),
            json!({
                "group":"服务","remark":"官网","revision":1,"dates":{"expires_at":expires}
            }),
            204,
        )
        .await;
    }
    let target = |id: i64, revision: i64, account_revision: i64| json!({ "id":id, "revision":revision, "account_revision":account_revision });
    let enable = |zones: Value| json!({"enabled":true,"zones":zones});
    site.call("PUT", PATH, enable(json!([])), 400).await;
    site.call(
        "PUT",
        PATH,
        enable(json!([target(1, 2, 1), target(1, 2, 1)])),
        400,
    )
    .await;
    let zones = json!([target(1, 2, 1), target(2, 2, 1), target(3, 1, 1)]);
    let result = site.call("PUT", PATH, enable(zones.clone()), 200).await;
    assert_eq!(result, json!({"updated":2,"skipped":1}));
    let stale = site
        .call("PUT", PATH, json!({"enabled":false,"zones":zones}), 200)
        .await;
    assert_eq!(stale["updated"], 0);
    let list = get(&site, "/api/dns").await;
    for z in &list["zones"].as_array().unwrap()[..2] {
        assert_eq!(z["expiry_notify"], true);
        assert_eq!(z["revision"], 3);
        assert_eq!(z["group"], "服务");
        assert_eq!(z["remark"], "官网");
        assert_eq!(z["expires_at"], expires);
    }
    assert_eq!(list["zones"][2]["expiry_notify"], false);
    let history = get(&site, HISTORY).await;
    assert_eq!(history["items"][0]["action"], "zone");
    assert_eq!(history["items"][0]["notification"], "off");
    input["revision"] = json!(1);
    input["notify"] = json!(false);
    site.call("PUT", ACCOUNT, input, 200).await;
    let off = |rev| json!({"enabled":false,"zones":[target(1,3,rev),target(2,3,rev)]});
    assert_eq!(site.call("PUT", PATH, off(1), 200).await["updated"], 0);
    assert_eq!(site.call("PUT", PATH, off(2), 200).await["updated"], 2);
    let blocked = site
        .call("PUT", PATH, enable(json!([target(1, 4, 2)])), 200)
        .await;
    assert_eq!(blocked["updated"], 0);
    assert_eq!(server.writes(), 0);
}
