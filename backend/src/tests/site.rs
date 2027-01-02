use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

fn logo(width: u32) -> String {
    let mut bytes = Vec::new();
    let encoder = png::Encoder::new(&mut bytes, width, 1);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&vec![0; width as usize]).unwrap();
    writer.finish().unwrap();
    format!("data:image/png;base64,{}", STANDARD.encode(bytes))
}

async fn public_info(site: &Site) -> Value {
    let response = site.request("GET", "/api/site", "", "", "").await;
    assert_eq!(response.status(), 200);
    let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn only_admin_can_change_public_site_and_changes_survive_reopen() {
    let site = Site::new(false).await;
    let defaults = json!({"name":"Gateway", "logo":""});
    assert_eq!(public_info(&site).await, defaults);
    let image = logo(96);
    let body = json!({"name":" 运维中心 ", "logo":image});
    for key in ["", "cookie", PUSH] {
        let response = site
            .request(
                "PUT",
                "/api/site",
                key,
                "application/json",
                &body.to_string(),
            )
            .await;
        assert_eq!(response.status(), 401);
    }
    assert_eq!(public_info(&site).await, defaults);
    let saved = site.call("PUT", "/api/site", body, 200).await;
    assert_eq!(saved, json!({"name":"运维中心","logo":image}));
    assert_eq!(public_info(&site).await, saved);
    site.call("PUT", "/api/site", defaults.clone(), 200).await;
    assert_eq!(public_info(&site).await, defaults);
    site.call("PUT", "/api/site", saved, 200).await;
    let db = site.db.clone();
    drop(site);
    let reopened = db.reopen().await;
    let info = reopened.site().await.unwrap();
    assert_eq!(info.name, "运维中心");
    assert_eq!(info.logo, image);
}

#[tokio::test]
async fn invalid_site_edits_leave_saved_name_and_logo_intact() {
    let site = Site::new(false).await;
    let saved = json!({"name":"消息站","logo":logo(1)});
    site.call("PUT", "/api/site", saved.clone(), 200).await;
    for update in [
        json!({"name":"  ","logo":""}),
        json!({"name":"多\n行","logo":""}),
        json!({"name":"站".repeat(33),"logo":""}),
        json!({"name":"站","logo":"https://example.org/icon.png"}),
        json!({"name":"站","logo":"data:image/svg+xml,<svg/>"}),
        json!({"name":"站","logo":"data:image/png;base64,iVBORw0KGgo="}),
        json!({"name":"站","logo":logo(97)}),
    ] {
        site.call("PUT", "/api/site", update, 400).await;
    }
    assert_eq!(public_info(&site).await, saved);
}

#[tokio::test]
async fn shared_page_escapes_the_current_site_name_and_uses_its_icon() {
    let site = Site::new(false).await;
    let mut cfg = site.call("GET", "/api/settings", Value::Null, 200).await;
    cfg["share"] = json!(true);
    cfg["base_url"] = json!("https://gateway.example.org");
    site.call("PUT", "/api/settings", cfg, 200).await;
    let message = site
        .call(
            "POST",
            "/push",
            json!({"title":"进度","content":"已完成"}),
            200,
        )
        .await;
    let path = message["results"][0]["share_url"]
        .as_str()
        .unwrap()
        .strip_prefix("https://gateway.example.org")
        .unwrap();
    let page = site.request("GET", path, "", "", "").await;
    let html =
        String::from_utf8(to_bytes(page.into_body(), 32768).await.unwrap().to_vec()).unwrap();
    assert!(html.contains("<header>Gateway</header>"));
    assert!(html.contains(r#"<link rel="icon" href="/gateway.svg">"#));

    let image = logo(12);
    site.call(
        "PUT",
        "/api/site",
        json!({"name":"A & <B>", "logo":image}),
        200,
    )
    .await;
    let page = site.request("GET", path, "", "", "").await;
    assert_eq!(page.status(), 200);
    let html =
        String::from_utf8(to_bytes(page.into_body(), 32768).await.unwrap().to_vec()).unwrap();
    assert!(html.contains("<title>进度 · A &amp; &lt;B&gt;</title>"));
    assert!(html.contains("<header>A &amp; &lt;B&gt;</header>"));
    assert!(html.contains(&format!(r#"<link rel="icon" href="{image}">"#)));
}
