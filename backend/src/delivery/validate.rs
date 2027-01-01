use super::{Channel, Url, host, permitted};
use crate::{Result, invalid};

pub fn endpoint(input: &str, local: bool) -> Result<Url> {
    let u = Url::parse(input).map_err(|_| invalid("请输入有效的 HTTP(S) 地址"))?;
    let domain = host(&u);
    if input.len() > 2048
        || input.chars().any(char::is_whitespace)
        || domain.is_empty()
        || u.password().is_some()
        || !u.username().is_empty()
        || u.fragment().is_some()
        || !matches!(u.scheme(), "http" | "https")
    {
        return Err(invalid("请填写不含用户名、密码和片段的 HTTP(S) 地址"));
    }
    if domain.parse().is_ok_and(|ip| !permitted(ip, local))
        || (!local && domain.trim_end_matches('.') == "localhost")
    {
        return Err(invalid("当前不允许访问本地或保留地址"));
    }
    Ok(u)
}

pub fn telegram_token(token: &str) -> bool {
    token.split_once(':').is_some_and(|(id, key)| {
        !id.is_empty()
            && id.bytes().all(|b| b.is_ascii_digit())
            && !key.is_empty()
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    })
}

fn onebot_id(s: &str) -> bool {
    s.strip_prefix("group_")
        .or_else(|| s.strip_prefix("user_"))
        .unwrap_or(s)
        .parse::<i64>()
        .is_ok_and(|n| n > 0)
}
fn validate_recipient(ch: &Channel, to: &str) -> Result<()> {
    if to.is_empty() {
        return Ok(());
    }
    let valid = to.len() <= 1024
        && !to.chars().any(char::is_control)
        && to.split('|').count() <= 32
        && to.split('|').all(|s| !s.is_empty() && s.len() <= 254)
        && match ch.kind.as_str() {
            "smtp" => to.split('|').all(|s| s.parse::<lettre::Address>().is_ok()),
            "onebot" => onebot_id(to),
            "feishu_app" => to.split_once(':').is_some_and(|(k, id)| {
                matches!(k, "open_id" | "union_id" | "user_id" | "email" | "chat_id")
                    && !id.is_empty()
                    && !id.contains('|')
                    && !id.chars().any(char::is_whitespace)
            }),
            "telegram" | "wechat_test" => {
                to.len() <= 128 && !to.contains('|') && !to.chars().any(char::is_whitespace)
            }
            "discord" => to == "@all" || to.split('|').all(|s| s.parse::<u64>().is_ok()),
            "feishu" | "wecom" | "wecom_app" | "dingtalk" => to
                .split('|')
                .all(|s| s.chars().all(|c| c.is_alphanumeric() || "_-@.".contains(c))),
            "webhook" | "websocket" => true,
            _ => false,
        };
    if !valid {
        return Err(invalid("接收人格式有误或通道不支持指定接收人"));
    }
    Ok(())
}

// Use effective recipients only for comparison. The channel default must stay private.
fn destinations(ch: &Channel, to: &str) -> Result<std::collections::BTreeSet<String>> {
    let kind = ch.kind.as_str();
    let value = match kind {
        "telegram" | "smtp" | "wechat_test" | "onebot" | "wecom_app" | "feishu_app"
            if to.is_empty() =>
        {
            ch.target.as_str()
        }
        "webhook"
            if !ch
                .config
                .template
                .as_ref()
                .is_some_and(|t| crate::template::uses(t, "to")) =>
        {
            ""
        }
        _ => to,
    };
    validate_recipient(ch, to)?;
    if kind == "onebot" {
        let (kind, id) = value.split_once('_').unwrap_or(("user", value));
        return Ok([format!("{kind}_{}", id.parse::<i64>().unwrap_or_default())].into());
    }
    if !matches!(
        kind,
        "smtp" | "wecom_app" | "feishu" | "wecom" | "discord" | "dingtalk"
    ) {
        return Ok([value.to_owned()].into());
    }
    let mut members = std::collections::BTreeSet::new();
    for part in value.split('|') {
        let target = match kind {
            "smtp" => {
                let (name, domain) = part
                    .rsplit_once('@')
                    .ok_or_else(|| invalid("请检查收件地址"))?;
                format!("{name}@{}", domain.to_ascii_lowercase())
            }
            "feishu" if part == "all" => "@all".to_owned(),
            "discord" if !matches!(part, "" | "@all") => part
                .parse::<u64>()
                .map_err(|_| invalid("请检查接收人"))?
                .to_string(),
            _ => part.to_owned(),
        };
        if !members.insert(target) {
            return Err(invalid("同一列表中不能重复指定接收人"));
        }
    }
    if members.len() > 1 && members.contains("@all") {
        return Err(invalid("@all 不能与其他接收人同时使用"));
    }
    Ok(members)
}

// A batch has at most 16 targets. Equal sets can be coalesced. Partially
// overlapping sets cannot be split without changing the provider payload.
#[derive(Default)]
pub struct Recipients(Vec<(i64, std::collections::BTreeSet<String>)>);

impl Recipients {
    pub fn insert(&mut self, ch: &Channel, to: &str) -> Result<bool> {
        let next = destinations(ch, to)?;
        for (id, prev) in &self.0 {
            if *id != ch.id {
                continue;
            }
            if prev == &next {
                return Ok(false);
            }
            if !prev.is_disjoint(&next)
                || (matches!(
                    ch.kind.as_str(),
                    "wecom_app" | "feishu" | "wecom" | "discord" | "dingtalk"
                ) && (prev.contains("@all") || next.contains("@all")))
            {
                return Err(invalid(
                    "同一通道的接收人列表有重叠，请合并或移除重复接收人",
                ));
            }
        }
        self.0.push((ch.id, next));
        Ok(true)
    }
}

pub fn validate(ch: &Channel, local: bool) -> Result<()> {
    let c = &ch.config;
    let kind = ch.kind.as_str();
    let secret = &ch.secret;
    if secret.len() > 2048
        || (secret.is_empty() && !matches!(kind, "group" | "smtp" | "onebot"))
        || (kind != "smtp" && secret.chars().any(char::is_whitespace))
        || ch.signing_key.len() > 512
        || (!ch.signing_key.is_empty() && !matches!(kind, "dingtalk" | "feishu"))
    {
        return Err(invalid("请检查通道地址、密钥与签名配置"));
    }
    if let Some(check) = &c.receipt {
        if kind != "webhook" {
            return Err(invalid("仅 Webhook 可配置业务回执"));
        }
        check.validate()?;
    }
    if kind != "webhook" && c.http.is_some() {
        return Err(invalid("仅 Webhook 可配置自定义 HTTP 请求"));
    }
    if let Some(template) = &c.template {
        if kind != "webhook" {
            return Err(invalid("仅 Webhook 可设置请求模板"));
        }
        crate::template::check_outbound(template)?;
    }
    if matches!(
        kind,
        "telegram"
            | "smtp"
            | "wechat_test"
            | "onebot"
            | "feishu_app"
            | "wecom_app"
            | "tencent_alarm"
    ) && ch.target.is_empty()
    {
        return Err(invalid("请填写默认接收人或告警策略 ID"));
    }
    if kind != "tencent_alarm" {
        destinations(ch, &ch.target)?;
    }
    if !c.server.is_empty() && matches!(kind, "bark" | "onebot") {
        let u = endpoint(&c.server, local)?;
        if u.query().is_some() || (u.scheme() != "https" && !local) {
            return Err(invalid("请填写不含查询参数的 HTTPS 服务地址"));
        }
    }
    let valid = match kind {
        "group" => secret.is_empty(),
        "telegram" => telegram_token(secret),
        "websocket" => {
            secret.len() >= 24
                && secret.len() <= 256
                && secret.bytes().all(|c| c.is_ascii_graphic())
        }
        "bark" => true,
        "smtp" => {
            if c.server.is_empty() || c.server.contains(['/', ':', '?', '#', '@', '[', ']']) {
                return Err(invalid("请填写 SMTP 主机名"));
            }
            endpoint(&format!("https://{}", c.server), local)?;
            let loopback = c.server.eq_ignore_ascii_case("localhost")
                || c.server
                    .parse::<std::net::Ipv4Addr>()
                    .is_ok_and(|ip| ip.is_loopback());
            if c.tls == "plain"
                && (!local || !loopback || !secret.is_empty() || !c.username.is_empty())
            {
                return Err(invalid("明文 SMTP 仅供显式启用的本地匿名中继"));
            }
            c.from.parse::<lettre::Address>().is_ok()
                && c.port > 0
                && matches!(c.tls.as_str(), "tls" | "starttls" | "plain")
                && (c.username.is_empty() == secret.is_empty())
        }
        "wechat_test" => !c.app_id.is_empty() && !c.template_id.is_empty(),
        "wecom_app" => {
            !c.app_id.is_empty()
                && c.agent_id.parse::<u64>().is_ok_and(|id| id > 0)
                && matches!(c.client.as_str(), "" | "app" | "wechat")
        }
        "feishu_app" => !c.app_id.is_empty(),
        "onebot" => !c.server.is_empty(),
        "tencent_alarm" => {
            !c.app_id.is_empty()
                && !c.region.is_empty()
                && ch
                    .target
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        }
        "webhook" => {
            let url = endpoint(secret, local)?;
            if let Some(http) = &c.http {
                http.validate(&url, local)?;
            }
            true
        }
        _ => {
            let url = endpoint(secret, false)?;
            let domain = host(&url);
            url.scheme() == "https"
                && url.port_or_known_default() == Some(443)
                && match kind {
                    "wecom" => {
                        domain == "qyapi.weixin.qq.com" && url.path() == "/cgi-bin/webhook/send"
                    }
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
                }
        }
    };
    if !valid {
        return Err(invalid("请检查通道类型、必填字段和服务地址"));
    }
    Ok(())
}
