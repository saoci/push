//! Only schema-specific integer codes and fixed local descriptions leave this
//! module. Provider responses routinely echo secret URLs, IPs and recipients.
use super::Failure;
use serde::Serialize;
use serde_json::Value;

#[derive(Clone, Serialize)]
pub struct Diagnostic {
    pub code: Option<String>,
    pub hint: &'static str,
    pub retry_recommended: bool,
}

const PLATFORM: &str = "平台错误码 ";
const RATE: (&str, &str, bool) = ("请求频率过高", "降低发送频率，待限流解除后再重试", true);
const ADDRESS: (&str, &str, bool) = (
    "机器人地址无效",
    "核对 Webhook 地址，确认机器人仍在群内",
    false,
);
const FORMAT: (&str, &str, bool) = (
    "消息格式或长度不符合要求",
    "检查正文、接收人和模板，尝试缩短消息或使用纯文本",
    false,
);
const ACCESS: (&str, &str, bool) = ("应用授权失败", "核对应用 ID、密钥和发送权限", false);
const IP: (&str, &str, bool) = (
    "来源地址未获授权",
    "核对服务出口 IP 和平台的可信 IP 配置",
    false,
);
const SCOPE: (&str, &str, bool) = (
    "接收人无效或不在可见范围内",
    "检查接收人 ID、所属组织和应用可见范围",
    false,
);

fn advice(kind: &str, code: i32) -> (&'static str, &'static str, bool) {
    match (kind, code) {
        ("telegram", 429)
        | ("dingtalk", 130101)
        | ("wecom" | "wecom_app" | "wechat_test", 45009)
        | ("feishu" | "feishu_app", 9499 | 11232) => RATE,
        ("telegram", 401 | 404) => ("机器人授权失败", "核对 Bot Token 是否正确或已被重置", false),
        ("telegram", 403) => (
            "机器人没有发送权限",
            "确认用户已启动会话，机器人未被屏蔽并有群内发言权限",
            false,
        ),
        ("telegram", 400) => (
            "请求参数或会话无效",
            "检查 Chat ID、会话状态和消息格式",
            false,
        ),
        ("dingtalk", 310000) => (
            "机器人安全校验失败",
            "核对关键词、加签密钥、系统时间和出口 IP",
            false,
        ),
        ("dingtalk", 450103) => ("无权提醒所有人", "移除 @all 或检查群管理权限", false),
        ("dingtalk", 400102) | ("feishu", 19007) => ("机器人已停用", "在群设置中启用机器人", false),
        ("dingtalk", 300001 | 40035)
        | ("wecom", 93000)
        | ("feishu", 19001)
        | ("discord", 10015 | 50027) => ADDRESS,
        ("wecom" | "wecom_app", 40058)
        | ("feishu", 11246)
        | ("feishu_app", 230025 | 230099)
        | ("discord", 50035) => FORMAT,
        ("wecom_app" | "wechat_test", 40001 | 40014 | 42001)
        | ("feishu_app", 230027 | 99991663 | 99991664 | 99991668) => ACCESS,
        ("wecom_app", 60020) | ("feishu", 19022) => IP,
        ("wecom_app", 40003 | 60021 | 81013) | ("feishu_app", 230013 | 230034) => SCOPE,
        ("feishu", 19021) => ("机器人签名校验失败", "核对加签密钥和服务器时间", false),
        ("feishu", 19024) => (
            "未匹配安全关键词",
            "检查每段消息是否包含机器人所需的关键词",
            false,
        ),
        ("feishu_app", 230002 | 230006) => (
            "机器人不可用",
            "检查应用是否启用机器人能力，是否已加入目标群",
            false,
        ),
        ("http", 429) => RATE,
        ("http", 401 | 403) => ("身份验证或授权失败", "核对凭据、请求签名与访问权限", false),
        ("http", 404 | 410) => ("地址无效", "检查目标 URL 是否正确，服务是否仍然有效", false),
        ("webhook", _) => (
            "业务校验失败",
            "对照目标接口文档，检查请求模板和回执成功条件",
            false,
        ),
        ("tencent_alarm", _) => (
            "腾讯云告警接口拒绝了请求",
            "检查凭据、地域、告警策略和接口可用性",
            false,
        ),
        ("http", 400 | 413 | 415 | 422) => FORMAT,
        _ => (
            "目标服务拒绝了消息",
            "在平台文档中核对错误码，检查配置和消息内容",
            false,
        ),
    }
}

pub(super) fn code(kind: &str, reply: &Value) -> Option<i32> {
    let field = match kind {
        "telegram" => &reply["error_code"],
        "onebot" => &reply["retcode"],
        "wecom" | "wecom_app" | "wechat_test" | "dingtalk" => &reply["errcode"],
        "feishu" => reply.get("code").unwrap_or(&reply["StatusCode"]),
        "feishu_app" | "discord" | "bark" | "tencent_alarm" => &reply["code"],
        _ => return None,
    };
    i32::try_from(field.as_i64()?).ok().filter(|n| *n != 0)
}

pub(super) fn rejection(kind: &str, reply: &Value) -> Failure {
    let Some(n) = code(kind, reply) else {
        return super::REJECTED.into();
    };
    // Several errors share one status. Narrow it without copying the text.
    let reason = match (kind, n) {
        ("telegram", 400) => match reply["description"].as_str().unwrap_or("") {
            s if s.contains("chat not found") => "未找到会话",
            s if s.contains("parse entities") => "消息格式解析失败",
            s if s.contains("too long") => "消息过长",
            _ => advice(kind, n).0,
        },
        ("dingtalk", 310000) => match reply["errmsg"].as_str().unwrap_or("") {
            s if s.contains("keyword") => "未匹配安全关键词",
            s if s.contains("sign") => "机器人签名校验失败",
            s if s.contains("whitelist") => IP.0,
            _ => advice(kind, n).0,
        },
        _ => advice(kind, n).0,
    };
    Failure::Rejected(format!("{reason}（{PLATFORM}{n}）"))
}

// Derive the same structured advice for live replies and stored messages.
// The persisted error field only contains locally generated, sanitized text.
pub fn diagnostic(kind: &str, failure_kind: &str, error: &str) -> Diagnostic {
    let number = |prefix: &str| -> Option<i32> {
        let (_, rest) = error.split_once(prefix)?;
        let end = rest
            .find(|c: char| !c.is_ascii_digit() && c != '-')
            .unwrap_or(rest.len());
        rest[..end].parse().ok()
    };
    let (code, guidance) = if let Some(n) = number(PLATFORM).or_else(|| number("业务错误码 "))
    {
        (Some(n.to_string()), advice(kind, n))
    } else if let Some(n) = number("HTTP ") {
        (Some(format!("HTTP {n}")), advice("http", n))
    } else {
        let guidance = match kind {
            "websocket" => ("", "等客户端重新连接且可接收消息后再重试", true),
            "smtp" => ("", "检查 SMTP 凭据、TLS 模式、发件地址和收件地址", false),
            "webhook" => ("", "核对请求模板、业务回执字段及成功值的类型", false),
            "tencent_alarm" => ("", "检查告警策略、地域、凭证和接口可用性", false),
            _ => ("", "核对通道设置、目标地址和网络连接", false),
        };
        (None, guidance)
    };
    let (hint, retry_recommended) = match failure_kind {
        "rejected" => (guidance.1, guidance.2),
        "partial" => ("先核对已收到的分段和接收人，仅补发缺少的内容", false),
        _ => ("先在目标平台核对接收记录，避免重复发送", false),
    };
    Diagnostic {
        code,
        hint,
        retry_recommended,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::delivery::accepted;
    use serde_json::json;

    #[test]
    fn status_codes_select_local_guidance_without_echoing_response_text() {
        for (kind, data, code, hint, retry) in [
            (
                "telegram",
                json!({"ok":false,"error_code":400,"description":"Bad Request: chat not found for private-recipient"}),
                "400",
                "Chat ID",
                false,
            ),
            (
                "dingtalk",
                json!({"errcode":310000,"errmsg":"sign not match: private-key"}),
                "310000",
                "加签",
                false,
            ),
            (
                "dingtalk",
                json!({"errcode":130101}),
                "130101",
                "频率",
                true,
            ),
            (
                "wecom",
                json!({"errcode":93000,"errmsg":"invalid webhook url https://private-url"}),
                "93000",
                "Webhook",
                false,
            ),
            (
                "feishu",
                json!({"StatusCode":19024,"StatusMessage":"private-content"}),
                "19024",
                "关键词",
                false,
            ),
            ("feishu", json!({"code":11232}), "11232", "频率", true),
            (
                "onebot",
                json!({"status":"failed","retcode":100,"wording":"private-user"}),
                "100",
                "平台",
                false,
            ),
        ] {
            let Err(Failure::Rejected(error)) = accepted(kind, &data) else {
                panic!("recognized provider rejection expected")
            };
            assert!(!error.contains("private"));
            let diag = diagnostic(kind, "rejected", &error);
            assert_eq!(diag.code.as_deref(), Some(code));
            assert!(diag.hint.contains(hint));
            assert_eq!(diag.retry_recommended, retry);
            for outcome in ["partial", "unknown"] {
                let diag = diagnostic(kind, outcome, &error);
                assert!(!diag.retry_recommended);
                assert!(diag.hint.contains("核对"));
            }
        }
    }

    #[test]
    fn unexpected_fields_are_not_treated_as_status_codes() {
        for value in [
            json!("private"),
            json!("123"),
            json!(424242424242_i64),
            json!(1.5),
            json!(true),
        ] {
            let failure = rejection(
                "telegram",
                &json!({"ok":false,"error_code":value,"description":"token:private"}),
            );
            let Failure::Rejected(error) = failure else {
                panic!()
            };
            assert_eq!(error, crate::delivery::REJECTED);
            assert!(diagnostic("telegram", "rejected", &error).code.is_none());
        }
        assert!(code("webhook", &json!({"code":123})).is_none());
    }
}
