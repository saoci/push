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
