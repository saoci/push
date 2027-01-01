use super::{Channel, Delivery, Message, accepted, signature, target, transport};
use crate::template;
use reqwest::Url;
use serde_json::{Value, json};

fn to_list(to: &str) -> Vec<&str> {
    to.split('|').filter(|s| !s.is_empty()).collect()
}

pub(super) fn feishu(m: &Message, mentions: &str) -> (&'static str, Value) {
    let prefix = to_list(mentions)
        .into_iter()
        .map(|id| {
            let v = if id == "@all" { "all" } else { id };
            if m.render_mode == "raw" {
                format!("<at user_id=\"{v}\"></at> ")
            } else {
                format!("<at id={v}></at> ")
            }
        })
        .collect::<String>();
    if m.render_mode == "raw" {
        ("text", json!({"text":format!("{prefix}{}",m.text())}))
    } else {
        (
            "interactive",
            json!({
                "config":{"wide_screen_mode":true},
                "elements":[{"tag":"div","text":{"tag":"lark_md","content":format!("{prefix}{}",m.markdown())}}]
            }),
        )
    }
}

pub(super) fn discord(m: &Message) -> Value {
    let text = if m.render_mode == "raw" {
        m.text()
    } else {
        m.markdown()
    };
    if m.to.is_empty() {
        return json!({"content":text,"allowed_mentions":{"parse":[]}});
    }
    if m.to == "@all" {
        return json!({"content":format!("@everyone {text}"),"allowed_mentions":{"parse":["everyone"]}});
    }
    let ids = to_list(&m.to);
    let prefix = ids.iter().map(|id| format!("<@{id}> ")).collect::<String>();
    json!({"content":format!("{prefix}{text}"),"allowed_mentions":{"parse":[],"users":ids}})
}

pub(super) fn wecom(m: &Message) -> Value {
    if m.render_mode != "raw" {
        let prefix = to_list(&m.to)
            .into_iter()
            .map(|id| format!("<@{id}> "))
            .collect::<String>();
        return json!({"msgtype":"markdown","markdown":{"content":format!("{prefix}{}",m.markdown())}});
    }
    let mut body = json!({"msgtype":"text","text":{"content":m.text()}});
    if !m.to.is_empty() {
        body["text"]["mentioned_list"] = json!(to_list(&m.to))
    }
    body
}

fn ding(m: &Message) -> Value {
    let mut body = if m.render_mode == "raw" {
        json!({"msgtype":"text","text":{"content":m.text()}})
    } else {
        json!({"msgtype":"markdown","markdown":{"title":m.subject(),"text":m.markdown()}})
    };
    if !m.to.is_empty() {
        body["at"] = if m.to == "@all" {
            json!({"isAtAll":true})
        } else {
            json!({"isAtAll":false,"atUserIds":to_list(&m.to)})
        }
    }
    body
}

fn webhook(ch: &Channel, m: &Message) -> Delivery<Value> {
    if let Some(template) = &ch.config.template {
        let fields = [
            ("title", &m.title),
            ("description", &m.description),
            ("content", &m.content),
            ("channel", &ch.name),
            ("to", &m.to),
            ("uuid", &m.uuid),
        ]
        .map(|(key, val)| (key.to_owned(), val.clone()));
        let mut vars: template::Vars = fields.into();
        vars.insert("url".into(), m.link().to_owned());
        return template::render(template, &vars).map_err(|e| e.1.into());
    }
    Ok(json!({"title":m.title,"content":m.summary_and_content(),"channel":ch.name}))
}

fn onebot(to: &str, text: String) -> Delivery<Value> {
    let (ty, id) = to.split_once('_').unwrap_or(("user", to));
    let id = id.parse::<i64>().map_err(|_| "QQ 号格式错误")?;
    if ty == "group" {
        Ok(json!({"message_type":"group","group_id":id,"message":text,"auto_escape":true}))
    } else {
        Ok(json!({"message_type":"private","user_id":id,"message":text,"auto_escape":true}))
    }
}

pub(super) fn request(ch: &Channel, m: &Message, ms: u128) -> Delivery<(Url, Value)> {
    let c = &ch.config;
    let mut url = match ch.kind.as_str() {
        "bark" => {
            let base = if c.server.is_empty() {
                "https://api.day.app"
            } else {
                c.server.trim_end_matches('/')
            };
            transport::url(&format!("{base}/push"))?
        }
        "onebot" => transport::url(&format!("{}/send_msg", c.server.trim_end_matches('/')))?,
        _ => transport::url(&ch.secret)?,
    };
    let body = match ch.kind.as_str() {
        "bark" => {
            let mut body =
                json!({"device_key":ch.secret,"title":m.title,"body":m.summary_and_content()});
            if !m.link().is_empty() {
                body["url"] = json!(m.link())
            }
            body
        }
        "feishu" => {
            let (kind, content) = feishu(m, &m.to);
            let mut body = json!({"msg_type":kind});
            body[if kind == "text" { "content" } else { "card" }] = content;
            if !ch.signing_key.is_empty() {
                let seconds = (ms / 1000).to_string();
                let sign = signature(&format!("{seconds}\n{}", ch.signing_key), "");
                body["timestamp"] = json!(seconds);
                body["sign"] = json!(sign)
            }
            body
        }
        "dingtalk" => {
            if !ch.signing_key.is_empty() {
                let sign = signature(&ch.signing_key, &format!("{ms}\n{}", ch.signing_key));
                url.query_pairs_mut()
                    .append_pair("timestamp", &ms.to_string())
                    .append_pair("sign", &sign);
            }
            ding(m)
        }
        "wecom" => wecom(m),
        "discord" => discord(m),
        "onebot" => onebot(target(ch, m), m.text())?,
        "webhook" => webhook(ch, m)?,
        _ => return Err("不支持的通道".into()),
    };
    Ok((url, body))
}

pub async fn send(ch: &Channel, m: &Message, local: bool) -> Delivery<()> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| "系统时间无效")?;
    let (url, body) = request(ch, m, now.as_millis())?;
    if ch.kind == "webhook"
        && let Some(http) = &ch.config.http
    {
        return http
            .send(url, &body, ch.config.receipt.as_ref(), local)
            .await;
    }
    let allow = local && matches!(ch.kind.as_str(), "webhook" | "onebot" | "bark");
    let mut req = transport::post(url, &body, allow).await?;
    if ch.kind == "onebot" && !ch.secret.is_empty() {
        req = req.bearer_auth(&ch.secret)
    }
    if let Some(receipt) = &ch.config.receipt {
        return receipt.check(&transport::read(req, true).await?);
    }
    let check = !matches!(ch.kind.as_str(), "webhook" | "discord");
    let reply = transport::read_for(req, check, &ch.kind).await?;
    if check {
        accepted(&ch.kind, &reply)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_bot_payloads_use_the_correct_timestamp_and_message_type() {
        let mut m = Message::default();
        m.body.content = "**alert**".into();
        m.body.to = "@all".into();
        m.body.render_mode = "markdown".into();
        let mut ch = Channel {
            kind: "feishu".into(),
            signing_key: "key".into(),
            secret: "https://open.feishu.cn/open-apis/bot/v2/hook/key".into(),
            ..Default::default()
        };
        let (_, fs) = request(&ch, &m, 1700000000123).unwrap();
        assert_eq!(fs["timestamp"], "1700000000");
        assert_eq!(fs["sign"], "q6Oev4Wrs23QSZVkmQVsgFJ6N6asqz82R5NA5r3kxD0=");
        assert_eq!(fs["msg_type"], "interactive");
        ch.kind = "dingtalk".into();
        ch.secret = "https://oapi.dingtalk.com/robot/send?access_token=abc".into();
        let (url, ding) = request(&ch, &m, 1700000000123).unwrap();
        let args: std::collections::HashMap<_, _> = url.query_pairs().collect();
        assert_eq!(args["sign"], "h1vcFV1EpUOfGSaDiG/pLPzLgwqmp94MAuEo1DSx7ZU=");
        assert_eq!(args["access_token"], "abc");
        assert_eq!(ding["at"]["isAtAll"], true);
        assert_eq!(ding["msgtype"], "markdown");
    }
}
