//! Tencent Cloud Monitor SendCustomAlarmMsg uses the legacy v2 signing protocol.
use super::{Channel, Delivery, Message, transport};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::hmac;
use std::{
    collections::BTreeMap,
    time::{SystemTime, UNIX_EPOCH},
};

fn request(ch: &Channel, m: &Message, now: u64, nonce: u32) -> Delivery<reqwest::Url> {
    let mut params = BTreeMap::from([
        ("Action", "SendCustomAlarmMsg".to_string()),
        ("Region", ch.config.region.clone()),
        ("SecretId", ch.config.app_id.clone()),
        ("Timestamp", now.to_string()),
        ("Nonce", nonce.to_string()),
        ("policyId", ch.target.clone()),
        (
            "msg",
            if m.description.is_empty() {
                m.text()
            } else {
                m.description.clone()
            },
        ),
    ]);
    let query = params
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");
    let source = format!("GETmonitor.api.qcloud.com/v2/index.php?{query}");
    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, ch.secret.as_bytes());
    let signed = STANDARD.encode(hmac::sign(&key, source.as_bytes()).as_ref());
    params.insert("Signature", signed);
    let mut url = transport::url("https://monitor.api.qcloud.com/v2/index.php")?;
    url.query_pairs_mut().extend_pairs(&params);
    Ok(url)
}

pub async fn send(ch: &Channel, m: &Message) -> Delivery<()> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "系统时间无效")?;
    let nonce = getrandom::u32().map_err(|_| "无法生成请求编号")? & 0x7fff_ffff;
    let reply = transport::get(request(ch, m, now.as_secs(), nonce)?).await?;
    if reply["code"]
        .as_i64()
        .ok_or_else(super::Failure::unconfirmed)?
        != 0
    {
        return Err(super::diagnostics::rejection(&ch.kind, &reply));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn monitor_v2_signs_raw_values_in_parameter_order() {
        let mut ch = Channel {
            secret: "key".into(),
            target: "cm-test".into(),
            ..Default::default()
        };
        ch.config.region = "ap-shanghai".into();
        ch.config.app_id = "project".into();
        let mut m = Message::default();
        m.body.content = "alert".into();
        let url = request(&ch, &m, 1700000000, 42).unwrap();
        assert_eq!(url.host_str(), Some("monitor.api.qcloud.com"));
        let query: std::collections::HashMap<_, _> = url.query_pairs().collect();
        assert_eq!(query["Signature"], "ZP1YJbC7RLxl50kdmAITWV76ZJg=");
        assert_eq!(query["Action"], "SendCustomAlarmMsg");
    }
}
