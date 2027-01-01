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
