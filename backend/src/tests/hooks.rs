use super::*;

#[tokio::test]
async fn webhook_mapping_is_bounded_and_fixed_to_one_destination() {
    let site = Site::new(false).await;
    let template = json!({"title":"来自 $name","content":"$message","render_mode":"markdown"});
    let mut hook = json!({"name":"monitor","channel_id":1,"enabled":true,
        "fields":{"name":"/repo/name","message":"$.events[0].body"},"template":template});
    hook["template"]["channel"] = json!("$name");
    site.call("POST", "/api/webhooks", hook.clone(), 400).await;
    hook["template"] = template.clone();
    let res = site.call("POST", "/api/webhooks", hook.clone(), 201).await;
    let key = res["key"].as_str().unwrap();
    let path = format!("/webhook/{key}");
    let payload = json!({"repo":{"name":"测试"},"events":[{"body":"$name\"}\n中文"}]});
    let result = site.call("POST", &path, payload.clone(), 200).await;
    assert!(result.get("results").is_none());
    let row = &site.list().await["items"][0];
    assert_eq!(row["content"], "$name\"}\n中文");
    assert_eq!(row["title"], "来自 测试");
    assert!(
        !site
            .call("GET", "/api/webhooks", Value::Null, 200)
            .await
            .to_string()
            .contains(key)
    );
    site.call("POST", &path, json!({}), 400).await;
    hook["enabled"] = json!(false);
    site.call("PUT", "/api/webhooks/1", hook.clone(), 204).await;
    site.call("POST", &path, payload.clone(), 404).await;
    site.call("POST", "/api/webhooks/1/rotate", Value::Null, 200)
        .await;
    hook["enabled"] = json!(true);
    site.call("PUT", "/api/webhooks/1", hook, 204).await;
    site.call("POST", &path, payload, 404).await;
    site.call("DELETE", "/api/webhooks/1", Value::Null, 204)
        .await;
    assert_eq!(site.list().await["total"], 1);
}

#[tokio::test]
async fn preview_uses_real_extraction_rules_without_sending_or_saving() {
    let site = Site::new(false).await;
    let mut hook = json!({"name":"monitor","channel_id":1,"enabled":true,
        "fields":{"n":"alerts.#","states":"alerts.#.status","first":"alerts[0].status","key":"/a~1b","time":"@timestamp"},
        "template":{"title":"$n alerts","content":"$states $first $key $time","async":true}});
    let payload =
        json!({"alerts":[{"status":"ok"},{"status":"failed"}],"a/b":"literal","@timestamp":"noon"});
    let path = "/api/webhooks/preview";
    let sample = json!({"hook":hook,"payload":payload});
    assert_eq!(
        site.request("POST", path, PUSH, "application/json", &sample.to_string())
            .await
            .status(),
        401
    );
    let preview = site.call("POST", path, sample, 200).await;
    assert_eq!(preview["message"]["title"], "2 alerts");
    assert_eq!(
        preview["message"]["content"],
        r#"["ok","failed"] ok literal noon"#
    );
    assert_eq!(preview["async"], true);
    assert_eq!(site.list().await["total"], 0);
    assert_eq!(
        site.call("GET", "/api/webhooks", Value::Null, 200).await,
        json!([])
    );
    site.call(
        "POST",
        path,
        json!({"hook":hook,"payload":{"alerts":[{}]}}),
        400,
    )
    .await;
    for bad in [
        "alerts[abc]",
        "alerts[0",
        "alerts..status",
        "alerts.#(x).name",
        "alerts.#.#",
        "/bad~2",
    ] {
        hook["fields"]["n"] = json!(bad);
        site.call("POST", "/api/webhooks", hook.clone(), 400).await;
    }
}

#[tokio::test]
async fn disabled_targets_and_storage_conflicts_are_caught_before_hook_activation() {
    let site = Site::new(false).await;
    for (name, enabled) in [("online", true), ("offline", false)] {
        site.call("POST","/api/channels",json!({
            "name":name,"kind":"websocket","secret":"test-key-for-offline-socket","enabled":enabled
        }),201).await;
    }
    site.call(
        "POST",
        "/api/channels",
        json!({
            "name":"invalid team","kind":"group","enabled":true,"members":[{"id":2},{"id":3}]
        }),
        201,
    )
    .await;
    site.call("PUT", "/api/channels/2/default", Value::Null, 204)
        .await;
    let mut cfg = site.call("GET", "/api/settings", Value::Null, 200).await;
    cfg["persist"] = json!(false);
    site.call("PUT", "/api/settings", cfg, 200).await;
    let base = json!({"name":"monitor","enabled":true,"channel_id":2,"fields":{},"template":{"content":"x"}});
    site.call("POST", "/api/webhooks", base.clone(), 201).await;
    for (id, queued) in [(1, false), (2, true), (3, false), (4, false)] {
        let mut hook = base.clone();
        hook["name"] = json!("bad");
        hook["channel_id"] = json!(id);
        hook["template"]["async"] = json!(queued);
        site.call(
            "POST",
            "/api/webhooks/preview",
            json!({"hook":hook,"payload":{}}),
            400,
        )
        .await;
        site.call("POST", "/api/webhooks", hook.clone(), 400).await;
        site.call("PUT", "/api/webhooks/1", hook, 400).await;
    }
    let list = site.call("GET", "/api/webhooks", Value::Null, 200).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["name"], "monitor");
}

#[tokio::test]
async fn upgrade_keeps_v2_members_in_order_and_hook_keys_bound_to_the_original_target() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v2.db");
    let key = "a".repeat(64);
    {
        let db = tokio_rusqlite::rusqlite::Connection::open(&path).unwrap();
        for sql in [
            include_str!("../schema.sql"),
            include_str!("../store/expand.sql"),
            include_str!("../store/outcomes.sql"),
        ] {
            db.execute_batch(sql).unwrap();
        }
        db.execute_batch(
            "INSERT INTO channels(name,kind) VALUES('offline','websocket'),('team','group');
            INSERT INTO members VALUES(3,2,'user',0),(3,1,'',1);",
        )
        .unwrap();
        db.execute("INSERT INTO hooks(name,enabled,key_hash,channel_id,fields,template) VALUES('test',1,?,3,'{}','{\"content\":\"hello\"}')",[auth::digest(&key)]).unwrap();
    }
    for _ in 0..2 {
        let db = store::Db::open(path.clone()).await.unwrap();
        let channels = db.channels().await.unwrap();
        assert_eq!(channels[2].members[0].id, 2);
        assert_eq!(channels[2].members[0].to, "user");
        assert_eq!(channels[2].members[1].id, 1);
        let hook = db.hook(key.clone()).await.unwrap();
        assert_eq!(json!(hook.channel_id), 3);
        assert_eq!(hook.transform(&json!({})).unwrap().content, "hello");
        db.run(|db| {
            let mut s = db.prepare("PRAGMA foreign_key_check")?;
            assert!(!s.exists([])?);
            Ok(())
        })
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn filtered_fields_render_identically_in_preview_and_real_delivery() {
    let site = Site::new(false).await;
    let hook = json!({
        "name":"metrics", "channel_id":null, "enabled":true,
        "fields":{
            "first":r#"alerts.#(status=="firing").labels.name"#,
            "all":r#"alerts.#(labels.severity=="critical")#.labels.name"#,
            "names":{"path":r#"alerts.#(labels.severity=="critical")#.labels.name"#,"join":"、"},
            "host":"ho?t.n*",
            "tags":{"path":"tags","join":"\n"},
            "zone":{"path":"zone","optional":true},
            "owner":{"path":r#"alerts.#(status=="pending").owner"#,"default":"未分配"}
        },
        "template":{"title":"$host $first","content":"$all $names $tags $owner$zone"}
    });
    let payload = json!({"host":{"name":"机房"},"tags":["一","二"],"alerts":[
        {"status":"resolved","labels":{"name":"a","severity":"warning"}},
        {"status":"firing","labels":{"name":"b","severity":"critical"}},
        {"status":"firing","labels":{"name":"c","severity":"critical"}}
    ]});
    let result = site
        .call(
            "POST",
            "/api/webhooks/preview",
            json!({"hook":hook,"payload":payload}),
            200,
        )
        .await;
    assert_eq!(result["message"]["title"], "机房 b");
    assert_eq!(
        result["message"]["content"],
        "[\"b\",\"c\"] b、c 一\n二 未分配"
    );
    assert_eq!(site.list().await["total"], 0);
    let entry = site.call("POST", "/api/webhooks", hook.clone(), 201).await;
    let path = format!("/webhook/{}", entry["key"].as_str().unwrap());
    site.call("POST", &path, payload, 200).await;
    let list = site.call("GET", "/api/webhooks", Value::Null, 200).await;
    assert_eq!(list[0]["fields"], hook["fields"]);
    assert!(list[0].get("revision").is_none());
    let msg = &site.list().await["items"][0];
    assert_eq!(msg["content"], result["message"]["content"]);
    assert_eq!(msg["title"], result["message"]["title"]);
}

#[tokio::test]
async fn invalid_filters_and_oversized_rules_fail_before_save() {
    let site = Site::new(false).await;
    let mut hook =
        json!({"name":"x","channel_id":1,"enabled":true,"fields":{},"template":{"content":"$v"}});
    for bad in [
        json!(r#"alerts.#(status=="firing")tail"#),
        json!("alerts.#(status=bad)"),
        json!("alerts.#(status==foo)"),
        json!("alerts.#(status==[])"),
        json!("alerts.#(status==true"),
        json!("alerts.#(status==true)#.#"),
        json!("alerts.#(x==true)##"),
        json!("alerts.#(x==true)."),
        json!("alerts.#(x==true).#(a==0)"),
        json!("alerts.#(x%7)"),
        json!("alerts.#(a..b==1)"),
        json!({"path":""}),
        json!({"path":"abc","join":"x".repeat(65)}),
        json!({"path":"abc","default":"x".repeat(2049)}),
        json!({"path":"x".repeat(257)}),
    ] {
        hook["fields"]["v"] = bad;
        site.call("POST", "/api/webhooks", hook.clone(), 400).await;
    }
    hook["fields"]["v"] = json!({"path":"items","join":"x".repeat(64)});
    let payload = json!({"items":vec![1;4096]});
    site.call(
        "POST",
        "/api/webhooks/preview",
        json!({"hook":hook,"payload":payload}),
        400,
    )
    .await;
    assert_eq!(
        site.call("GET", "/api/webhooks", Value::Null, 200).await,
        json!([])
    );
}

#[tokio::test]
async fn only_explicit_null_follows_the_current_default() {
    let site = Site::new(false).await;
    let missing = json!({"name":"missing","enabled":true,"fields":{},"template":{"content":"hi"}});
    let response = site
        .request(
            "POST",
            "/api/webhooks",
            "session",
            "application/json",
            &missing.to_string(),
        )
        .await;
    assert_eq!(response.status(), 422);
    let mut hook = json!({"name":"fixed","channel_id":1,"enabled":true,"fields":{},"template":{"content":"hi"}});
    let fixed = site.call("POST", "/api/webhooks", hook.clone(), 201).await;
    hook["name"] = json!("follow");
    hook["channel_id"] = Value::Null;
    let dynamic = site.call("POST", "/api/webhooks", hook, 201).await;
    let list = site.call("GET", "/api/webhooks", Value::Null, 200).await;
    assert_eq!(list[0].get("channel_id"), Some(&Value::Null));
    assert_eq!(list[1]["channel_id"], 1);
    let path = |v: &Value| format!("/webhook/{}", v["key"].as_str().unwrap());
    site.call("POST", &path(&dynamic), json!({}), 200).await;
    site.call("POST","/api/channels",json!({"name":"offline","kind":"websocket","enabled":true,"secret":"offline-client-for-local-test"}),201).await;
    site.call("PUT", "/api/channels/2/default", Value::Null, 204)
        .await;
    site.call("POST", &path(&fixed), json!({}), 200).await;
    site.call("POST", &path(&dynamic), json!({}), 502).await;
    let list = site.list().await;
    assert_eq!(list["items"][0]["channel_id"], 2);
    assert_eq!(list["items"][1]["channel_id"], 1);
    assert_eq!(list["items"][2]["channel_id"], 1);
}

#[tokio::test]
async fn edited_or_rotated_hooks_cannot_dispatch_using_stale_rules() {
    let dir = tempfile::tempdir().unwrap();
    let db = store::Db::open(dir.path().join("stale.db")).await.unwrap();
    let rule = || {
        serde_json::from_value(json!({"name":"x","channel_id":null,"enabled":true,"fields":{},"template":{"content":"hi"}})).unwrap()
    };
    let (id, key) = db.save_hook(None, rule()).await.unwrap();
    let key = key.unwrap();
    let check = |revision| {
        let scope = auth::Scope::Hook {
            hash: auth::digest(&key),
            revision,
        };
        let plan = input::Input {
            content: "test".into(),
            ..Default::default()
        }
        .normalize(false)
        .unwrap();
        db.reserve(scope, plan, Arc::new(Semaphore::new(1)))
    };
    let original = db.hook(key.clone()).await.unwrap();
    assert_eq!(
        check(original.revision).await.unwrap().jobs[0].channel.id,
        1
    );
    db.save_hook(Some(id), rule()).await.unwrap();
    assert!(check(original.revision).await.is_err());
    let modified = db.hook(key.clone()).await.unwrap();
    assert_eq!(
        check(modified.revision).await.unwrap().jobs[0].channel.id,
        1
    );
    db.rotate_hook(id).await.unwrap();
    assert!(check(modified.revision).await.is_err());
}

#[tokio::test]
async fn webhook_idempotency_is_isolated_by_hook_key() {
    let site = Site::new(false).await;
    for name in ["one", "two"] {
        let rule = json!({"name":name,"channel_id":null,"enabled":true,"fields":{"v":"msg"},"template":{"content":"$v"}});
        let hook = site.call("POST", "/api/webhooks", rule, 201).await;
        let path = format!("/webhook/{}", hook["key"].as_str().unwrap());
        let mut first = Value::Null;
        for (msg, status, replayed) in [
            ("same", 200, false),
            ("same", 200, true),
            ("changed", 409, false),
        ] {
            let req = Request::post(&path)
                .header("Idempotency-Key", "event-42")
                .body(Body::from(json!({"msg":msg}).to_string()))
                .unwrap();
            let response = site.router.clone().oneshot(req).await.unwrap();
            assert_eq!(response.status(), status);
            if status == 200 {
                let raw = to_bytes(response.into_body(), usize::MAX).await.unwrap();
                let json: Value = serde_json::from_slice(&raw).unwrap();
                assert_eq!(json["replayed"], replayed);
                if replayed {
                    assert_eq!(json["uuid"], first)
                } else {
                    first = json["uuid"].clone()
                }
            }
        }
    }
    assert_eq!(site.list().await["total"], 2);
}

#[test]
fn nested_filters_support_typed_comparisons_and_quoted_punctuation() {
    use store::hooks::Field;
    let doc = json!({"nodes":[
        {"name":"机房 A","tags":["dev","east"],"n":1,"enabled":true,"id":9007199254740992_u64},
        {"name":"机房 B","tags":["prod"],"n":2.5,"enabled":false,"id":9007199254740993_u64},
        {"name":"c.)\"","tags":[],"n":4}
    ],"null":null,"/a.b":42});
    for (path, expected) in [
        (r#"nodes.#(tags.#(=="prod")).name"#, "机房 B"),
        (r#"nodes.#(name%"机? *")#.n"#, "[1,2.5]"),
        (r#"nodes.#(name!%"机? *").name"#, "c.)\""),
        (r#"nodes.#(name=="c.)\"").n"#, "4"),
        ("nodes.#(id==9007199254740993).name", "机房 B"),
        ("nodes.#(enabled!=true).name", "机房 B"),
        ("nodes.#(n<2.5)#.n", "[1]"),
        ("nodes.#(n>=2.5)#.n", "[2.5,4]"),
        ("nodes.#(n>2.5)#.n", "[4]"),
        ("nodes.#(n <= 2.5)#.n", "[1,2.5]"),
        ("nodes.#(n==0)#.name", "[]"),
        ("null", "null"),
        ("/~1a.b", "42"),
    ] {
        let field = Field::Path(path.into());
        assert_eq!(field.extract(&doc, &mut 1000).unwrap(), expected, "{path}");
    }
    let strict = Field::Path("nodes.#(n==0).name".into());
    assert!(strict.extract(&doc, &mut 1000).is_err());
    let wildcard = Field::Path("*".into());
    assert!(wildcard.extract(&doc, &mut 0).is_err());
    for (options, expected) in [
        (json!({"path":"null","default":"fallback"}), "fallback"),
        (json!({"path":"none","optional":true}), ""),
        (
            json!({"path":"nodes.#(tags.#(==\"bad\")).name","default":"unknown"}),
            "unknown",
        ),
    ] {
        let field: Field = serde_json::from_value(options).unwrap();
        assert_eq!(field.extract(&doc, &mut 1000).unwrap(), expected);
    }
    assert!(serde_json::from_value::<Field>(json!({"path":"any","typo":true})).is_err());
}

#[tokio::test]
async fn saved_templates_preview_without_delivery_and_keep_variables_literal() {
    let site = Site::new(false).await;
    let template = json!({"title":"$project 发布","content":"$project · $version\n金额 $$$amount，字面值 $$project",
        "description":"$version","render_mode":"markdown","url":"$link"});
    let body = json!({"name":"  上线通知  ","template":template});
    for (method, path) in [
        ("GET", "/api/templates"),
        ("POST", "/api/templates"),
        ("POST", "/api/templates/preview"),
        ("PUT", "/api/templates/1"),
        ("DELETE", "/api/templates/1"),
    ] {
        let response = site
            .request(method, path, PUSH, "application/json", &body.to_string())
            .await;
        assert_eq!(response.status(), 401);
    }
    let created = site.call("POST", "/api/templates", body.clone(), 201).await;
    assert_eq!(created["name"], "上线通知");
    assert_eq!(
        created["variables"],
        json!(["amount", "link", "project", "version"])
    );
    assert_eq!(created["template"], template);
    let list = site.call("GET", "/api/templates", Value::Null, 200).await;
    assert_eq!(list, json!([created]));
    site.call("POST", "/api/templates", body.clone(), 409).await;
    let vars = json!({"project":"项目 $version","version":"v1\n\"},\"channel\":\"other","amount":"42","link":"https://example.org/v1"});
    let data = json!({"template":template,"variables":vars});
    let result = site
        .call("POST", "/api/templates/preview", data.clone(), 200)
        .await;
    assert_eq!(result["message"]["title"], "项目 $version 发布");
    assert_eq!(
        result["message"]["content"],
        "项目 $version · v1\n\"},\"channel\":\"other\n金额 $42，字面值 $project"
    );
    assert_eq!(result["message"]["url"], "https://example.org/v1");
    assert_eq!(result["message"]["to"], "");
    assert!(result["message"].get("channel").is_none());
    assert_eq!(site.list().await["total"], 0);
    assert_eq!(
        site.call("GET", "/api/templates", Value::Null, 200).await,
        list
    );
    let mut invalid = data.clone();
    invalid["variables"]["link"] = json!("javascript:alert(1)");
    site.call("POST", "/api/templates/preview", invalid, 400)
        .await;
    let mut extra = data.clone();
    extra["variables"]["to"] = json!("other");
    site.call("POST", "/api/templates/preview", extra, 400)
        .await;
    site.call(
        "POST",
        "/api/templates/preview",
        json!({"template":template}),
        400,
    )
    .await;
    let edited = json!({"name":"新版","template":{"content":"固定内容"}});
    site.call("PUT", "/api/templates/98", edited.clone(), 404)
        .await;
    let updated = site.call("PUT", "/api/templates/1", edited, 200).await;
    assert_eq!(updated["id"], created["id"]);
    assert_eq!(updated["name"], "新版");
    assert_eq!(updated["variables"], json!([]));
    site.call("DELETE", "/api/templates/1", Value::Null, 204)
        .await;
    site.call("DELETE", "/api/templates/1", Value::Null, 404)
        .await;
    assert_eq!(
        site.call("GET", "/api/templates", Value::Null, 200).await,
        json!([])
    );
    assert_eq!(site.list().await["total"], 0);
}

#[tokio::test]
async fn saved_templates_reject_routing_credentials_and_unbounded_expansion() {
    let site = Site::new(false).await;
    for key in [
        "channel", "channels", "to", "openid", "async", "token", "extra",
    ] {
        let template = json!({"content":"safe",key:"$bad"});
        site.call(
            "POST",
            "/api/templates",
            json!({"name":"bad","template":template}),
            400,
        )
        .await;
        site.call(
            "POST",
            "/api/templates/preview",
            json!({"template":template,"variables":{"bad":"x"}}),
            400,
        )
        .await;
    }
    let too_many = (0..33).map(|i| format!("$v{i}")).collect::<String>();
    let long_name = "$".to_string() + &"a".repeat(65);
    for template in [
        json!({"content":"$"}),
        json!({"content":"$项目"}),
        json!({"content":"$$$"}),
        json!({"title":"x"}),
        json!({"content":false}),
        json!({"content":"x","url":"javascript:$payload"}),
        json!({"content":"$v","render_mode":"$format"}),
        json!({"content":"x".repeat(12001)}),
        json!({"content":too_many}),
        json!({"content":long_name}),
    ] {
        site.call(
            "POST",
            "/api/templates",
            json!({"name":"bad","template":template}),
            400,
        )
        .await;
    }
    let data = json!({"template":{"content":"$v".repeat(128)},"variables":{"v":"x".repeat(1025)}});
    site.call("POST", "/api/templates/preview", data, 400).await;
    let data = json!({"template":{"description":"$v"},"variables":{"v":"x".repeat(12000)}});
    let summary = site.call("POST", "/api/templates/preview", data, 200).await;
    assert_eq!(
        summary["message"]["description"].as_str().unwrap().len(),
        12000
    );
    assert_eq!(summary["message"]["content"], "");
    assert_eq!(
        site.call("GET", "/api/templates", Value::Null, 200).await,
        json!([])
    );
    assert_eq!(site.list().await["total"], 0);
}

#[test]
fn template_variable_detection_and_render_share_the_same_dollar_scanner() {
    let source = "中文 $$to $$$to $name$name $$$$ $id_1 🚀";
    assert_eq!(
        template::variables(source).collect::<Vec<_>>(),
        ["to", "name", "name", "id_1"]
    );
    let vars = [
        ("to".to_string(), "张三".to_string()),
        ("name".into(), "$to".into()),
        ("id_1".into(), "42".into()),
    ]
    .into();
    let value = json!({"a":[source,"$$other"]});
    assert!(template::uses(&value, "to"));
    assert!(!template::uses(&value, "other"));
    assert_eq!(
        template::render(&value, &vars).unwrap()["a"][0],
        "中文 $to $张三 $to$to $$ 42 🚀"
    );
}

#[tokio::test]
async fn migrated_literal_wildcard_paths_never_fall_back_to_a_different_field() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    let key = "e".repeat(64);
    {
        let db = tokio_rusqlite::rusqlite::Connection::open(&path).unwrap();
        for sql in [
            include_str!("../schema.sql"),
            include_str!("../store/expand.sql"),
            include_str!("../store/outcomes.sql"),
        ] {
            db.execute_batch(sql).unwrap();
        }
        db.execute("INSERT INTO hooks(name,enabled,key_hash,channel_id,fields,template) VALUES('literal',1,?,1,?,?)",
            [auth::digest(&key),json!({"key":"data.*","heads":"rows.#[0]"}).to_string(),json!({"content":"$key $heads"}).to_string()]).unwrap();
    }
    for _ in 0..2 {
        let db = store::Db::open(path.clone()).await.unwrap();
        let hook = db.hook(key.clone()).await.unwrap();
        hook.validate().unwrap();
        let doc = json!({"data":{"*":"literal"},"rows":[[3,0],[4,1]]});
        assert_eq!(hook.transform(&doc).unwrap().content, "literal [3,4]");
        let wrong = json!({"data":{"other":"hidden"},"rows":[[3,0],[4,1]]});
        assert!(hook.transform(&wrong).is_err());
        assert_eq!(json!(hook)["fields"]["key"]["literal"], true);
    }
}
