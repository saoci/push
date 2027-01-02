use super::{Channel, Delivery, Message, REJECTED, bots, diagnostics, target, transport};
use crate::{App, auth};
use reqwest::Url;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

type Slot = Arc<tokio::sync::Mutex<Option<(Instant, String)>>>;
#[derive(Default)]
pub struct Tokens(Mutex<HashMap<String, Slot>>);

impl Tokens {
    fn entry(&self, ch: &Channel) -> Delivery<Slot> {
        // Channels pointing at the same application share a refresh lock.
        let key = auth::digest(&format!("{}\0{}\0{}", ch.kind, ch.config.app_id, ch.secret));
        let mut slots = self.0.lock().map_err(|_| "应用凭据缓存不可用")?;
        if slots.len() >= 512 {
            slots.retain(|_, value| Arc::strong_count(value) > 1);
        }
        Ok(slots.entry(key).or_default().clone())
    }
}

async fn authenticate(ch: &Channel) -> Delivery<(Instant, String)> {
    let id = &ch.config.app_id;
    let secret = &ch.secret;
    let (data, token_key, ttl_key) = match ch.kind.as_str() {
        "wecom_app" => {
            let mut url = transport::url("https://qyapi.weixin.qq.com/cgi-bin/gettoken")?;
            url.query_pairs_mut()
                .append_pair("corpid", id)
                .append_pair("corpsecret", secret);
            (transport::get(url).await?, "access_token", "expires_in")
        }
        "wechat_test" => {
            let mut url = transport::url("https://api.weixin.qq.com/cgi-bin/token")?;
            url.query_pairs_mut()
                .append_pair("grant_type", "client_credential")
                .append_pair("appid", id)
                .append_pair("secret", secret);
            (transport::get(url).await?, "access_token", "expires_in")
        }
        _ => {
            let url = transport::url(
                "https://open.feishu.cn/open-apis/auth/v3/tenant_access_token/internal",
            )?;
            let req =
                transport::post(url, &json!({"app_id":id,"app_secret":secret}), false).await?;
            (
                transport::read_for(req, true, &ch.kind).await?,
                "tenant_access_token",
                "expire",
            )
        }
    };
    if diagnostics::code(&ch.kind, &data).is_some() {
        return Err(diagnostics::rejection(&ch.kind, &data));
    }
    let token = data[token_key]
        .as_str()
        .filter(|t| !t.is_empty())
        .ok_or("应用授权失败，请核对凭据和可信 IP")?
        .to_owned();
    let ttl = data[ttl_key]
        .as_u64()
        .unwrap_or(300)
        .min(7200)
        .saturating_sub(120);
    Ok((Instant::now() + Duration::from_secs(ttl), token))
}

pub(super) fn request(ch: &Channel, m: &Message, token: &str) -> Delivery<(Url, Value)> {
    let to = target(ch, m);
    let description = if m.description.is_empty() {
        &m.content
    } else {
        &m.description
    };
    let (endpoint, body) = match ch.kind.as_str() {
        "wechat_test" => (
            "https://api.weixin.qq.com/cgi-bin/message/template/send",
            json!({
                "touser":to,"template_id":ch.config.template_id,"url":m.link(),
                "data":{"title":{"value":m.title},"description":{"value":description},"text":{"value":description},"content":{"value":m.content}}
            }),
        ),
        "wecom_app" => {
            let agent = ch
                .config
                .agent_id
                .parse::<u64>()
                .map_err(|_| "Agent ID 不正确")?;
            let mut obj = json!({"touser":to,"agentid":agent});
            let (kind, data) = if ch.config.client == "wechat" && !m.link().is_empty() {
                (
                    "textcard",
                    json!({"title":m.subject(),"description":m.summary_and_content(),"url":m.link()}),
                )
            } else if m.render_mode != "raw" && ch.config.client != "wechat" {
                ("markdown", json!({"content":m.markdown()}))
            } else {
                ("text", json!({"content":m.text()}))
            };
            obj["msgtype"] = json!(kind);
            obj[kind] = data;
            ("https://qyapi.weixin.qq.com/cgi-bin/message/send", obj)
        }
        "feishu_app" => {
            let (ty, id) = to.split_once(':').ok_or("飞书接收人格式有误")?;
            let mut url = transport::url("https://open.feishu.cn/open-apis/im/v1/messages")?;
            url.query_pairs_mut().append_pair("receive_id_type", ty);
            let (kind, data) = bots::feishu(m, "");
            return Ok((
                url,
                json!({"receive_id":id,"msg_type":kind,"content":data.to_string()}),
            ));
        }
        _ => return Err("应用类型错误".into()),
    };
    let mut url = transport::url(endpoint)?;
    url.query_pairs_mut().append_pair("access_token", token);
    Ok((url, body))
}

pub async fn send(app: &App, ch: &Channel, m: &Message) -> Delivery<()> {
    let slot = app.runtime.tokens.entry(ch)?;
    for attempt in 0..2 {
        let token = {
            let mut cache = slot.lock().await;
            if cache
                .as_ref()
                .is_none_or(|(expiry, _)| *expiry <= Instant::now())
            {
                *cache = Some(authenticate(ch).await?);
            }
            cache.as_ref().ok_or("应用凭据不可用")?.1.clone()
        };
        let (url, body) = request(ch, m, &token)?;
        let mut req = transport::post(url, &body, false).await?;
        let lark = ch.kind == "feishu_app";
        if lark {
            req = req.bearer_auth(&token)
        }
        let result = transport::read_for(req, true, &ch.kind).await?;
        let code = result[if lark { "code" } else { "errcode" }]
            .as_i64()
            .ok_or_else(super::Failure::unconfirmed)?;
        if code == 0 {
            if [
                "invaliduser",
                "invalidparty",
                "invalidtag",
                "unlicenseduser",
            ]
            .iter()
            .any(|&k| result[k].as_str().is_some_and(|v| !v.is_empty()))
            {
                return Err(super::Failure::Partial(
                    "部分接收人无效或未授权，请核实后再发送".into(),
                ));
            }
            return Ok(());
        }
        // Retry only an explicit token rejection, never an ambiguous transport error.
        if attempt == 0 && matches!(code, 40014 | 42001 | 99991663 | 99991664 | 99991668) {
            let mut cache = slot.lock().await;
            if cache.as_ref().is_some_and(|(_, t)| t == &token) {
                *cache = None
            }
            continue;
        }
        return Err(diagnostics::rejection(&ch.kind, &result));
    }
    Err(REJECTED.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn per_recipient_payloads() {
        let mut ch = Channel {
            kind: "wechat_test".into(),
            target: "open".into(),
            ..Default::default()
        };
        ch.config.template_id = "template-id".into();
        let mut m = Message::default();
        m.body.content = "报告".into();
        m.body.render_mode = "markdown".into();
        let (url, test) = request(&ch, &m, "x+y").unwrap();
        assert_eq!(test["data"]["description"]["value"], "报告");
        assert_eq!(test["touser"], "open");
        assert!(url.as_str().contains("x%2By"));
        ch.kind = "wecom_app".into();
        ch.config.agent_id = "123".into();
        m.body.to = "alex|li".into();
        let (_, corp) = request(&ch, &m, "test").unwrap();
        assert_eq!(corp["agentid"], 123);
        assert_eq!(corp["touser"], "alex|li");
        assert_eq!(corp["msgtype"], "markdown");
        ch.kind = "feishu_app".into();
        m.body.to = "chat_id:oc_123".into();
        let (url, fs) = request(&ch, &m, "test").unwrap();
        assert_eq!(url.query().unwrap(), "receive_id_type=chat_id");
        assert_eq!(fs["receive_id"], "oc_123");
        assert_eq!(fs["msg_type"], "interactive");
        assert!(fs["content"].as_str().unwrap().contains("报告"));
    }
}
