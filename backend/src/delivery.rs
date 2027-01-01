use crate::{
    Result, invalid,
    store::{Channel, Edit},
};
use reqwest::{Client, Url, redirect};
use serde_json::{Value, json};
use std::{net::IpAddr, time::Duration};

fn permitted(ip: IpAddr, local: bool) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            if ip.is_loopback() || ip.is_private() {
                return local;
            }
            let [a, b, c, _] = ip.octets();
            !ip.is_link_local()
                && !ip.is_documentation()
                && a != 0
                && a < 224
                && !(a == 100 && (64..=127).contains(&b))
                && !(a == 192 && ((b == 0 && c == 0) || (b == 88 && c == 99)))
                && !(a == 198 && (b == 18 || b == 19))
        }
        IpAddr::V6(ip) => {
            if ip.is_loopback() || ip.is_unique_local() {
                return local;
            }
            let [a, b, ..] = ip.segments();
            (0x2000..=0x3fff).contains(&a)
                && a != 0x2002
                && !(a == 0x2001 && (b <= 0x1ff || b == 0xdb8))
        }
    }
}

fn host(url: &Url) -> &str {
    url.host_str().unwrap_or_default().trim_matches(['[', ']'])
}

pub fn validate(edit: &Edit, local: bool) -> Result<()> {
    let secret = &edit.secret;
    if secret.is_empty() || secret.len() > 2048 || secret.chars().any(char::is_whitespace) {
        return Err(invalid("请检查通道地址或密钥"));
    }
    let kind = edit.kind.as_str();
    if kind == "telegram" {
        let Some((id, token)) = secret.split_once(':') else {
            return Err(invalid("Bot Token 格式有误"));
        };
        if id.is_empty()
            || !id.bytes().all(|b| b.is_ascii_digit())
            || token.is_empty()
            || !token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(invalid("Bot Token 格式有误"));
        }
        if edit.target.is_empty()
            || edit.target.len() > 128
            || edit.target.chars().any(char::is_whitespace)
        {
            return Err(invalid("请填写 Telegram Chat ID"));
        }
        return Ok(());
    }
    if !edit.target.is_empty() {
        return Err(invalid("此类型不支持额外的目标参数"));
    }
    if kind == "bark" {
        return Ok(());
    }
    let url = Url::parse(secret).map_err(|_| invalid("请填写有效的 Webhook URL"))?;
    let domain = host(&url);
    if domain.is_empty()
        || url.password().is_some()
        || !url.username().is_empty()
        || url.fragment().is_some()
        || !matches!(url.scheme(), "http" | "https")
    {
        return Err(invalid("请填写不含用户名、密码和片段的 HTTP(S) 地址"));
    }
    if kind != "webhook" && url.scheme() != "https" {
        return Err(invalid("机器人地址需使用 HTTPS"));
    }
    let valid = match kind {
        "webhook" => true,
        "wecom" => domain == "qyapi.weixin.qq.com" && url.path() == "/cgi-bin/webhook/send",
        "feishu" => {
            matches!(domain, "open.feishu.cn" | "open.larksuite.com")
                && url.path().starts_with("/open-apis/bot/")
        }
        "dingtalk" => domain == "oapi.dingtalk.com" && url.path() == "/robot/send",
        "discord" => {
            matches!(domain, "discord.com" | "discordapp.com")
                && url.path().starts_with("/api/webhooks/")
        }
        _ => false,
    };
    if !valid {
        return Err(invalid("通道类型与 Webhook 地址不匹配"));
    }
    if domain.parse().is_ok_and(|ip| !permitted(ip, local))
        || (!local && domain.trim_end_matches('.') == "localhost")
    {
        return Err(invalid("当前不允许访问本地或保留地址"));
    }
    Ok(())
}

fn payload(ch: &Channel, title: &str, content: &str) -> (String, Value) {
    let text = if title.is_empty() {
        content.to_owned()
    } else {
        format!("{title}\n{content}")
    };
    let body = match ch.kind.as_str() {
        "telegram" => {
            return (
                format!("https://api.telegram.org/bot{}/sendMessage", ch.secret),
                json!({"chat_id":ch.target,"text":text}),
            );
        }
        "bark" => {
            return (
                "https://api.day.app/push".into(),
                json!({"device_key":ch.secret,"title":title,"body":content}),
            );
        }
        "feishu" => json!({"msg_type":"text","content":{"text":text}}),
        "wecom" | "dingtalk" => json!({"msgtype":"text","text":{"content":text}}),
        "discord" => json!({"content":text,"allowed_mentions":{"parse":[]}}),
        _ => json!({"title":title,"content":content,"channel":ch.name}),
    };
    (ch.secret.clone(), body)
}

fn accepted(kind: &str, reply: &Value) -> bool {
    match kind {
        "telegram" => reply["ok"] == true,
        "bark" => reply["code"] == 200,
        "feishu" => reply
            .get("code")
            .or_else(|| reply.get("StatusCode"))
            .is_some_and(|v| v == 0),
        "dingtalk" | "wecom" => reply["errcode"] == 0,
        _ => false,
    }
}

async fn deliver(
    ch: &Channel,
    title: &str,
    content: &str,
    local: bool,
) -> std::result::Result<(), String> {
    let (endpoint, body) = payload(ch, title, content);
    let url = Url::parse(&endpoint).map_err(|_| "通道地址无效")?;
    let name = host(&url);
    let port = url.port_or_known_default().ok_or("端口无效")?;
    // Pin the checked answers to this request. Never follow a redirect with the message.
    let addresses: Vec<_> = tokio::net::lookup_host((name, port))
        .await
        .map_err(|_| "域名解析失败")?
        .collect();
    if addresses.is_empty()
        || addresses
            .iter()
            .any(|a| !permitted(a.ip(), local && ch.kind == "webhook"))
    {
        return Err("目标地址不允许访问".into());
    }
    let client = Client::builder()
        .redirect(redirect::Policy::none())
        .no_proxy()
        .resolve_to_addrs(name, &addresses)
        .connect_timeout(Duration::from_secs(5))
        .build()
        .map_err(|_| "无法创建连接")?;
    let mut resp = client
        .post(url)
        .json(&body)
        .send()
        .await
        .map_err(|_| "无法连接到目标服务")?;
    if !resp.status().is_success() {
        return Err(format!("目标服务返回 HTTP {}", resp.status().as_u16()));
    }
    if matches!(ch.kind.as_str(), "webhook" | "discord") {
        return Ok(());
    }
    // Third-party errors can contain credentials. Never store raw URLs or response bodies.
    let mut buf = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|_| "读取响应失败")? {
        if buf.len() + chunk.len() > 65536 {
            return Err("响应过大".into());
        }
        buf.extend_from_slice(&chunk);
    }
    let reply = serde_json::from_slice(&buf).map_err(|_| "响应格式异常")?;
    if !accepted(&ch.kind, &reply) {
        return Err("目标服务拒绝了消息，请检查配置和内容".into());
    }
    Ok(())
}

pub async fn send(ch: &Channel, title: &str, content: &str, local: bool) -> Option<String> {
    if ch.kind == "inbox" {
        return None;
    }
    tokio::time::timeout(Duration::from_secs(12), deliver(ch, title, content, local))
        .await
        .unwrap_or_else(|_| Err("投递超时，结果未知".into()))
        .err()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_policy() {
        for addr in [
            "127.0.0.1",
            "::1",
            "::ffff:127.0.0.1",
            "10.1.2.3",
            "192.168.1.1",
            "fc01::1",
            "172.16.0.1",
        ] {
            let ip = addr.parse().unwrap();
            assert!(!permitted(ip, false));
            assert!(permitted(ip, true));
        }
        for addr in [
            "::",
            "::ffff:169.254.169.254",
            "169.254.169.254",
            "fe80::1",
            "100.100.100.200",
            "2002:7f00:1::",
            "192.0.2.20",
            "255.255.255.255",
        ] {
            assert!(!permitted(addr.parse().unwrap(), true));
        }
        for addr in ["1.1.1.1", "2606:4700:4700::1111"] {
            assert!(permitted(addr.parse().unwrap(), false));
        }
    }

    #[test]
    fn provider_contracts() {
        let mut ch = Channel {
            id: 2,
            name: "alert".into(),
            kind: String::new(),
            secret: "secret".into(),
            target: "1234".into(),
            enabled: true,
            is_default: false,
        };
        for (kind, ok, expected) in [
            (
                "telegram",
                json!({"ok":true}),
                json!({"chat_id":"1234","text":"t\nc"}),
            ),
            (
                "bark",
                json!({"code":200}),
                json!({"device_key":"secret","title":"t","body":"c"}),
            ),
            (
                "wecom",
                json!({"errcode":0}),
                json!({"msgtype":"text","text":{"content":"t\nc"}}),
            ),
            (
                "dingtalk",
                json!({"errcode":0}),
                json!({"msgtype":"text","text":{"content":"t\nc"}}),
            ),
            (
                "feishu",
                json!({"code":0}),
                json!({"msg_type":"text","content":{"text":"t\nc"}}),
            ),
        ] {
            ch.kind = kind.into();
            assert_eq!(payload(&ch, "t", "c").1, expected);
            assert!(accepted(kind, &ok));
            assert!(!accepted(kind, &json!({"errcode":1,"code":400,"ok":false})));
            assert!(!accepted(kind, &json!({})));
        }
        ch.kind = "discord".into();
        assert_eq!(
            payload(&ch, "", "@everyone").1,
            json!({"content":"@everyone","allowed_mentions":{"parse":[]}})
        );
    }
}
