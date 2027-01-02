use super::*;

const PAGES: &str = "/api/status-pages";
const DEFAULT: &str = "/api/status-pages/1";
const SECOND: &str = "/api/status-pages/2";
const STATUS: &str = "/api/status";
const TEAM: &str = "/api/status/team";

fn page(slug: &str) -> Value {
    json!({"title":"团队状态","slug":slug,"published":true,"logo":"","services":[],"announcements":[]})
}

fn edit(mut page: Value) -> Value {
    page.as_object_mut().unwrap().remove("id");
    page
}

fn delete_path(page: &Value) -> String {
    format!("{SECOND}?revision={}", page["revision"])
}

fn service(id: i64, name: &str, group: &str) -> Value {
    json!({"monitor_id":id,"name":name,"group":group})
}

async fn public(site: &Site, path: &str, expected: u16) -> Value {
    dispatch::reply(site, "GET", path, "", Value::Null, expected).await
}

async fn heartbeat(site: &Site, name: &str, alias: &str) {
    site.call(
        "POST",
        "/api/monitors",
        json!({"name":name,"public_name":alias,"kind":"heartbeat"}),
        201,
    )
    .await;
}

#[tokio::test]
async fn anonymous_reads_are_scoped_to_one_published_page() {
    let site = Site::new(false).await;
    for (method, path) in [
        ("GET", PAGES),
        ("POST", PAGES),
        ("GET", DEFAULT),
        ("PUT", DEFAULT),
        ("DELETE", DEFAULT),
    ] {
        for key in ["", "cookie", PUSH] {
            assert_eq!(
                site.request(method, path, key, "application/json", "{}")
                    .await
                    .status(),
                401
            );
        }
    }
    heartbeat(&site, "confidential one", "Main").await;
    heartbeat(&site, "confidential two", "").await;
    heartbeat(&site, "hidden", "").await;
    let mut config = page("team");
    config["published"] = json!(false);
    config["services"] = json!([service(2, "任务", "后台"), service(1, "接口", "")]);
    let draft = site.call("POST", PAGES, config, 201).await;
    assert_eq!(draft["id"], 2);
    assert_eq!(
        public(&site, TEAM, 404).await,
        public(&site, "/api/status/absent", 404).await
    );
    let mut body = edit(draft);
    body["published"] = json!(true);
    let saved = site.call("PUT", SECOND, body.clone(), 200).await;
    assert_eq!(saved["revision"], 2);
    site.call("PUT", SECOND, body, 409).await;
    let view = public(&site, TEAM, 200).await;
    assert_eq!(
        view,
        json!({
            "at":view["at"],"title":"团队状态","logo":"","announcements":[],
            "items":[
                {"kind":"heartbeat","name":"任务","group":"后台","status":"unknown","day":[0,0],"days":[]},
                {"kind":"heartbeat","name":"接口","status":"unknown","day":[0,0],"days":[]}
            ]
        })
    );
    let main = public(&site, STATUS, 200).await;
    assert_eq!(main["items"].as_array().unwrap().len(), 1);
    assert_eq!(main["items"][0]["name"], "Main");
    let monitor = site.call("GET", "/api/monitors/2", Value::Null, 200).await;
    assert_eq!(monitor["config"]["public_name"], "");
    assert_eq!(monitor["status_pages"][0]["name"], "任务");

    let mut rename = edit(saved);
    rename["slug"] = json!("new-url");
    let mut renamed = edit(site.call("PUT", SECOND, rename, 200).await);
    public(&site, TEAM, 404).await;
    public(&site, "/api/status/new-url", 200).await;
    renamed["published"] = json!(false);
    let offline = site.call("PUT", SECOND, renamed, 200).await;
    public(&site, "/api/status/new-url", 404).await;
    site.call("DELETE", &delete_path(&offline), Value::Null, 204)
        .await;
    site.call("GET", SECOND, Value::Null, 404).await;
    assert_eq!(public(&site, STATUS, 200).await["items"], main["items"]);
    assert_eq!(
        site.call("GET", "/api/monitors/2", Value::Null, 200).await["status_pages"],
        json!([])
    );
}

#[tokio::test]
async fn announcements_only_appear_during_their_window_on_their_own_page() {
    let site = Site::new(false).await;
    let at = public(&site, STATUS, 200).await["at"].as_i64().unwrap();
    let mut config = page("team");
    let active = json!({"title":"维护","content":"计划内\n<文本>","start":at-300,"end":at+300});
    let always = json!({"title":"常驻","content":"说明","start":null,"end":null});
    config["announcements"] = json!([
        {"title":"已结束","content":"过期","end":at},
        active,
        {"title":"未开始","content":"草稿","start":at+3600},
        always
    ]);
    let saved = site.call("POST", PAGES, config, 201).await;
    assert_eq!(saved["announcements"].as_array().unwrap().len(), 4);
    assert_eq!(
        public(&site, TEAM, 200).await["announcements"],
        json!([active, always])
    );
    assert_eq!(public(&site, STATUS, 200).await["announcements"], json!([]));
    let list = site.call("GET", PAGES, Value::Null, 200).await;
    assert_eq!(list[1]["announcement_count"], 4);
    assert_eq!(list[1]["service_count"], 0);
    assert_eq!(list[1]["published"], true);
}

#[tokio::test]
async fn default_aliases_sync_in_both_directions_and_invalidate_stale_editors() {
    let site = Site::new(false).await;
    heartbeat(&site, "internal", "").await;
    let mut main = edit(site.call("GET", DEFAULT, Value::Null, 200).await);
    main["services"] = json!([service(1, "新名称", "业务")]);
    let saved = edit(site.call("PUT", DEFAULT, main, 200).await);
    let monitor = site.call("GET", "/api/monitors/1", Value::Null, 200).await;
    assert_eq!(monitor["config"]["public_name"], "新名称");
    let mut cfg = monitor["config"].clone();
    cfg["public_name"] = json!("主站");
    site.call("PUT", "/api/monitors/1", cfg, 200).await;
    site.call("PUT", DEFAULT, saved, 409).await;
    let item = &public(&site, STATUS, 200).await["items"][0];
    assert_eq!(item["name"], "主站");
    assert_eq!(item["group"], "业务");
    let updated = edit(site.call("GET", DEFAULT, Value::Null, 200).await);
    for (field, value) in [("published", json!(false)), ("slug", json!("other"))] {
        let mut change = updated.clone();
        change[field] = value;
        site.call("PUT", DEFAULT, change, 400).await;
    }
    site.call(
        "DELETE",
        &format!("{DEFAULT}?revision={}", updated["revision"]),
        Value::Null,
        400,
    )
    .await;
    site.call("DELETE", "/api/monitors/1", Value::Null, 204)
        .await;
    site.call("PUT", DEFAULT, updated, 409).await;
    assert_eq!(public(&site, STATUS, 200).await["items"], json!([]));
}

#[tokio::test]
async fn stale_monitor_edits_cannot_republish_a_withdrawn_service() {
    let site = Site::new(false).await;
    let path = "/api/monitors/1";
    heartbeat(&site, "internal", "备份").await;
    let mut stale = site.call("GET", path, Value::Null, 200).await["config"].clone();
    assert!(stale["revision"].is_string());
    let mut main = edit(site.call("GET", DEFAULT, Value::Null, 200).await);
    main["services"] = json!([]);
    let withdrawn = site.call("PUT", DEFAULT, main, 200).await;
    assert_eq!(public(&site, STATUS, 200).await["items"], json!([]));

    stale["grace"] = json!(60);
    site.call("PUT", path, stale.clone(), 409).await;
    stale.as_object_mut().unwrap().remove("revision");
    site.call("PUT", path, stale, 400).await;
    assert_eq!(site.call("GET", DEFAULT, Value::Null, 200).await, withdrawn);
    assert_eq!(public(&site, STATUS, 200).await["items"], json!([]));

    let mut current = site.call("GET", path, Value::Null, 200).await["config"].clone();
    assert_eq!(current["grace"], 0);
    assert_eq!(current["public_name"], "");
    current["grace"] = json!(60);
    site.call("PUT", path, current, 200).await;
    assert_eq!(public(&site, STATUS, 200).await["items"], json!([]));
}

#[tokio::test]
async fn monitor_versions_track_configuration_but_not_heartbeats_or_other_pages() {
    let site = Site::new(false).await;
    let path = "/api/monitors/1";
    let created = site
        .call(
            "POST",
            "/api/monitors",
            json!({"name":"internal","kind":"heartbeat","public_name":"主站"}),
            201,
        )
        .await;
    let mut cfg = site.call("GET", "/api/monitors", Value::Null, 200).await[0]["config"].clone();
    let mut subpage = page("team");
    subpage["services"] = json!([service(1, "子页", "")]);
    site.call("POST", PAGES, subpage, 201).await;
    let beat = format!("/heartbeat/{}", created["key"].as_str().unwrap());
    assert_eq!(site.request("POST", &beat, "", "", "").await.status(), 204);
    assert_eq!(
        site.call("GET", path, Value::Null, 200).await["config"],
        cfg
    );
    cfg["interval"] = json!(3600);
    site.call("PUT", path, cfg.clone(), 200).await;
    cfg["interval"] = json!(7200);
    site.call("PUT", path, cfg, 409).await;
    let current = site.call("GET", path, Value::Null, 200).await["config"].clone();
    assert_eq!(current["interval"], 3600);
    let until = public(&site, STATUS, 200).await["at"].as_i64().unwrap() + 3600;
    site.call("PUT", "/api/monitors/1/mute", json!({"until":until}), 204)
        .await;
    site.call("PUT", path, current, 409).await;
    assert_eq!(
        site.call("GET", path, Value::Null, 200).await["config"]["mute_until"],
        until
    );
}

#[tokio::test]
async fn stale_delete_confirmation_cannot_remove_a_newly_published_page() {
    let site = Site::new(false).await;
    heartbeat(&site, "internal", "").await;
    let mut cfg = page("team");
    cfg["published"] = json!(false);
    cfg["services"] = json!([service(1, "对外服务", "")]);
    let draft = site.call("POST", PAGES, cfg, 201).await;
    let old = delete_path(&draft);
    let mut publish = edit(draft);
    publish["published"] = json!(true);
    let current = site.call("PUT", SECOND, publish, 200).await;
    site.call("DELETE", SECOND, Value::Null, 400).await;
    site.call("DELETE", &old, Value::Null, 409).await;
    assert_eq!(site.call("GET", SECOND, Value::Null, 200).await, current);
    assert_eq!(
        public(&site, TEAM, 200).await["items"][0]["name"],
        "对外服务"
    );
    let latest = delete_path(&current);
    site.call("DELETE", &latest, Value::Null, 204).await;
    site.call("DELETE", &latest, Value::Null, 404).await;
    public(&site, TEAM, 404).await;
}

#[tokio::test]
async fn invalid_replacements_roll_back_page_and_selection() {
    let site = Site::new(false).await;
    heartbeat(&site, "internal", "").await;
    let mut config = page("team");
    config["services"] = json!([service(1, "公开", "")]);
    let saved = site.call("POST", PAGES, config.clone(), 201).await;
    site.call("POST", PAGES, config.clone(), 409).await;
    site.call("PUT", SECOND, config, 400).await;
    let other = site.call("POST", PAGES, page("other"), 201).await;
    let mut conflict = edit(other);
    conflict["slug"] = json!("team");
    site.call("PUT", "/api/status-pages/3", conflict, 409).await;
    for (field, value) in [
        ("slug", json!("")),
        ("slug", json!("-team")),
        ("slug", json!("team-")),
        ("slug", json!("Team")),
        ("slug", json!("a/b")),
        ("slug", json!("a".repeat(49))),
        ("title", json!(" ")),
        ("title", json!("a".repeat(81))),
        ("logo", json!("https://example.org/logo.png")),
        ("services", json!([service(1, "   ", "")])),
        ("services", json!([service(1, "别名", &"a".repeat(61))])),
        (
            "services",
            json!([service(1, "A", ""), service(1, "B", "")]),
        ),
        (
            "services",
            json!([service(1, "A", ""), service(999, "B", "")]),
        ),
        (
            "announcements",
            json!([{"title":"A","content":"B","start":50,"end":50}]),
        ),
        (
            "announcements",
            json!([{"title":"A","content":"b".repeat(2001)}]),
        ),
        (
            "announcements",
            json!(vec![json!({"title":"A","content":"B"}); 21]),
        ),
    ] {
        let mut change = edit(saved.clone());
        change["title"] = json!("修改");
        change[field] = value;
        site.call("PUT", SECOND, change, 400).await;
    }
    assert_eq!(site.call("GET", SECOND, Value::Null, 200).await, saved);
}

#[tokio::test]
async fn restart_preserves_public_aliases_and_keeps_private_monitors_hidden() {
    let db = store::Db::test().await;
    db.run(async |db| {
        for alias in ["旧别名", "", "第二项"] {
            let config = serde_json::from_value(
                json!({"name":"internal","kind":"heartbeat","public_name":alias}),
            )
            .unwrap();
            store::monitors::save(db, None, config, false).await?;
        }
        Ok(())
    })
    .await
    .unwrap();
    let reopened = db.reopen().await;
    for db in [&db, &reopened] {
        db.read(async |db| {
            let public = store::monitors::pages::public(db, "").await?;
            assert_eq!(public["items"].as_array().unwrap().len(), 2);
            assert_eq!(public["items"][0]["name"], "旧别名");
            assert_eq!(public["items"][1]["name"], "第二项");
            assert_eq!(
                store::monitors::detail(db, 1).await?["config"]["public_name"],
                "旧别名"
            );
            assert_eq!(
                store::monitors::detail(db, 2).await?["status_pages"],
                json!([])
            );
            Ok(())
        })
        .await
        .unwrap();
    }
}

#[cfg(web_assets)]
#[tokio::test]
async fn public_links_require_a_published_page_even_with_a_trailing_slash() {
    let site = Site::new(false).await;
    let mut body = page("web");
    body["published"] = json!(false);
    let mut draft = edit(site.call("POST", PAGES, body, 201).await);
    for path in ["/status/web", "/status/web/", "/status/other"] {
        assert_eq!(site.request("GET", path, "", "", "").await.status(), 404);
    }
    draft["published"] = json!(true);
    let current = site.call("PUT", SECOND, draft, 200).await;
    for path in ["/status", "/status/web", "/status/web/"] {
        let response = site.request("GET", path, "", "", "").await;
        assert_eq!(response.status(), 200);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "text/html; charset=utf-8"
        );
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    }
    site.call("DELETE", &delete_path(&current), Value::Null, 204)
        .await;
    assert_eq!(
        site.request("GET", "/status/web", "", "", "")
            .await
            .status(),
        404
    );
}
