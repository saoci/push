use crate::store::Channel;
use reqwest::Url;
use serde_json::Value;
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

mod diagnostics;
pub use diagnostics::{Diagnostic, diagnostic};
pub(crate) mod outbound;
mod receipt;
mod segments;
pub use receipt::Receipt;
mod validate;
pub use validate::{Recipients, endpoint, validate};

pub mod apps;
mod bots;
mod smtp;
pub mod socket;
pub mod telegram;
mod tencent;
pub(crate) mod transport;
use crate::store::Message;
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::hmac;

#[derive(Debug)]
pub enum Failure {
    Rejected(String),
    Unknown(String),
    Partial(String),
}

impl From<&str> for Failure {
    fn from(reason: &str) -> Self {
        Self::Rejected(reason.into())
    }
}
impl Failure {
    fn unconfirmed() -> Self {
        Self::Unknown("目标服务未返回有效的投递结果，请先核对".into())
    }
}
type Delivery<T> = std::result::Result<T, Failure>;
const REJECTED: &str = "目标服务拒绝了消息，请检查配置和内容";

fn signature(key: &str, input: &str) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes());
    STANDARD.encode(hmac::sign(&key, input.as_bytes()).as_ref())
}
fn target<'a>(ch: &'a Channel, m: &'a Message) -> &'a str {
    if m.to.is_empty() { &ch.target } else { &m.to }
}

impl Message {
    fn link(&self) -> &str {
        if !self.url.is_empty() {
            &self.url
        } else {
            self.share_url.as_deref().unwrap_or_default()
        }
    }
    fn subject(&self) -> &str {
        if self.title.is_empty() {
            "Gateway"
        } else {
            &self.title
        }
    }
    fn summary_and_content(&self) -> String {
        if self.summary().is_empty() {
            self.content.clone()
        } else {
            format!("{}\n\n{}", self.description, self.content)
        }
    }
    fn text(&self) -> String {
        let mut parts = Vec::new();
        if !self.title.is_empty() {
            parts.push(self.title.clone())
        }
        parts.push(self.summary_and_content());
        if !self.url.is_empty() {
            parts.push(self.url.clone())
        }
        parts.join("\n")
    }
    fn markdown(&self) -> String {
        let mut result = Vec::new();
        if !self.title.is_empty() {
            result.push(format!("**{}**", self.title))
        }
        if !self.summary().is_empty() {
            result.push(self.description.clone())
        }
        if self.render_mode == "code" {
            let longest = self
                .content
                .split(|c| c != '\x60')
                .map(str::len)
                .max()
                .unwrap_or(0);
            let fence = "\x60".repeat(3.max(longest + 1));
            result.push(format!("{fence}\n{}\n{fence}", self.content))
        } else {
            result.push(self.content.clone())
        }
        if !self.url.is_empty() {
            result.push(self.url.clone())
        }
        result.join("\n\n")
    }
}

fn accepted(kind: &str, reply: &Value) -> Delivery<()> {
    // A missing acknowledgment can mean the provider accepted the request.
    // Only a recognizable rejection should make a message eligible for retry.
    let ok = match kind {
        "telegram" => reply["ok"].as_bool(),
        "onebot" => match (reply["status"].as_str(), reply["retcode"].as_i64()) {
            (Some("ok"), Some(0)) => Some(true),
            (Some("failed"), Some(_)) => Some(false),
            _ => None,
        },
        "bark" => reply["code"].as_i64().map(|code| code == 200),
        "feishu" => reply
            .get("code")
            .or_else(|| reply.get("StatusCode"))
            .and_then(Value::as_i64)
            .map(|code| code == 0),
        "dingtalk" | "wecom" => reply["errcode"].as_i64().map(|code| code == 0),
        _ => None,
    };
    match ok {
        Some(true) => Ok(()),
        Some(false) => Err(diagnostics::rejection(kind, reply)),
        None => Err(Failure::unconfirmed()),
    }
}

async fn bounded(
    timeout: Duration,
    deliver: impl AsyncFnOnce(&mut usize) -> Delivery<()>,
) -> Delivery<()> {
    let mut confirmed = 0;
    let result = tokio::time::timeout(timeout, deliver(&mut confirmed))
        .await
        .unwrap_or_else(|_| Err(Failure::Unknown("投递超时，结果未知".into())));
    result.map_err(|failure| {
        if confirmed == 0 {
            return failure;
        }
        let (Failure::Rejected(reason) | Failure::Unknown(reason) | Failure::Partial(reason)) =
            failure;
        Failure::Partial(format!(
            "前 {confirmed} 段已发送，后续投递中断。{reason}。请勿整条重发"
        ))
    })
}

pub async fn send(app: &crate::App, ch: &Channel, m: &Message) -> Option<Failure> {
    bounded(Duration::from_secs(30), async |confirmed| {
        if ch.kind == "telegram" {
            return telegram::send(ch, m, confirmed).await;
        }
        for part in segments::split(ch, m)? {
            match ch.kind.as_str() {
                "inbox" => Ok(()),
                "smtp" => smtp::send(ch, &part, app.local_hooks).await,
                "websocket" => app.runtime.clients.send(ch, &part).await,
                "wecom_app" | "wechat_test" | "feishu_app" => apps::send(app, ch, &part).await,
                "tencent_alarm" => tencent::send(ch, &part).await,
                _ => bots::send(ch, &part, app.local_hooks).await,
            }?;
            *confirmed += 1;
        }
        Ok(())
    })
    .await
    .err()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn partial_sends_remain_partial_on_rejection_and_timeout() {
        let problem = bounded(Duration::from_secs(2), async |confirmed| {
            *confirmed = 2;
            accepted("wecom", &json!({"errcode":45009}))
        })
        .await;
        let Err(Failure::Partial(reason)) = problem else {
            panic!()
        };
        assert!(reason.contains("前 2 段"));
        let info = diagnostic("wecom", "partial", &reason);
        assert_eq!(info.code.as_deref(), Some("45009"));
        assert!(!info.retry_recommended);
        for count in [0, 1] {
            let result = bounded(Duration::from_millis(5), async |confirmed| {
                *confirmed = count;
                std::future::pending().await
            })
            .await;
            if count == 0 {
                assert!(matches!(result, Err(Failure::Unknown(_))));
            } else {
                assert!(
                    matches!(result,Err(Failure::Partial(reason)) if reason.contains("前 1 段") && reason.contains("超时"))
                );
            }
        }
    }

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
            secret: "https://example.org/hook".into(),
            target: "1234".into(),
            enabled: true,
            ..Default::default()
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
            ch.secret = if kind == "bark" {
                "secret"
            } else {
                "https://example.org/hook"
            }
            .into();
            let m = Message {
                body: crate::input::Body {
                    title: "t".into(),
                    content: "c".into(),
                    render_mode: "raw".into(),
                    ..Default::default()
                },
                ..Default::default()
            };
            let body = if kind == "telegram" {
                telegram::payloads(&ch, &m).remove(0)
            } else {
                bots::request(&ch, &m, 0).unwrap().1
            };
            assert_eq!(body, expected);
            assert!(accepted(kind, &ok).is_ok());
            assert!(matches!(
                accepted(kind, &json!({"errcode":1,"code":400,"ok":false})),
                Err(Failure::Rejected(_))
            ));
            assert!(matches!(
                accepted(kind, &json!({})),
                Err(Failure::Unknown(_))
            ));
        }
        assert!(matches!(
            accepted("onebot", &json!({"retcode":1,"status":"async"})),
            Err(Failure::Unknown(_))
        ));
        ch.kind = "discord".into();
        assert_eq!(
            bots::request(
                &ch,
                &Message {
                    body: crate::input::Body {
                        content: "@everyone".into(),
                        render_mode: "raw".into(),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                0
            )
            .unwrap()
            .1,
            json!({"content":"@everyone","allowed_mentions":{"parse":[]}})
        );
    }
}
