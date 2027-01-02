//! Optional business acknowledgment for HTTP integrations. Never copy an
//! untrusted response (which may echo credentials or recipients) into history.
use super::{Delivery, Failure};
use crate::{Result, invalid};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    path: String,
    equals: Value,
    #[serde(default)]
    error_path: String,
}

fn valid(path: &str) -> bool {
    if path.is_empty() || path.len() > 256 || path.chars().any(char::is_control) {
        return false;
    }
    if path.starts_with('/') {
        return path.split('~').skip(1).all(|s| s.starts_with(['0', '1']));
    }
    path.split('.')
        .all(|part| !part.is_empty() && part.trim() == part && !part.contains(['[', ']', '*', '#']))
}

fn get<'a>(doc: &'a Value, path: &str) -> Option<&'a Value> {
    if path.starts_with('/') {
        return doc.pointer(path);
    }
    path.split('.').try_fold(doc, |v, part| {
        if v.is_array() {
            v.get(part.parse::<usize>().ok()?)
        } else {
            v.get(part)
        }
    })
}

fn code_path(path: &str) -> bool {
    path.rsplit(['.', '/']).next().is_some_and(|name| {
        matches!(
            name.to_ascii_lowercase().as_str(),
            "code"
                | "errcode"
                | "error_code"
                | "retcode"
                | "statuscode"
                | "status_code"
                | "errorcode"
        )
    })
}

fn reason(path: &str, value: &Value) -> Option<String> {
    if code_path(path)
        && let Some(n) = value.as_i64().and_then(|n| i32::try_from(n).ok())
    {
        return Some(format!("业务错误码 {n}"));
    }
    let message = value.as_str()?.to_ascii_lowercase();
    let hint = if message.contains("limit") || message.contains("频繁") || message.contains("限流")
    {
        "请求频率过高，请降低发送频率"
    } else if message.contains("token")
        || message.contains("auth")
        || message.contains("签名")
        || message.contains("权限")
    {
        "请核对目标服务的凭据与权限"
    } else if message.contains("invalid") || message.contains("参数") {
        "请检查请求模板与字段格式"
    } else if message.contains("quota") || message.contains("配额") {
        "请检查目标服务的剩余配额"
    } else {
        return None;
    };
    Some(hint.into())
}

impl Receipt {
    pub(crate) fn comparison(path: &str, equals: &Value) -> Self {
        Self {
            path: path.to_owned(),
            equals: equals.clone(),
            error_path: String::new(),
        }
    }

    pub fn validate(&self) -> Result<()> {
        if !valid(&self.path)
            || (!self.error_path.is_empty() && !valid(&self.error_path))
            || !(self.equals.is_boolean()
                || self.equals.is_number()
                || self.equals.as_str().is_some_and(|s| s.len() <= 128))
        {
            return Err(invalid(
                "请填写有效的回执路径，成功值可用布尔值、数字或短字符串",
            ));
        }
        Ok(())
    }

    pub fn check(&self, doc: &Value) -> Delivery<()> {
        let actual = get(doc, &self.path).ok_or_else(Failure::unconfirmed)?;
        // serde_json distinguishes integer and float storage. Compare across
        // representations only inside the range where every integer is exact.
        if actual.is_number()
            && self.equals.is_number()
            && (actual.is_f64() || self.equals.is_f64())
        {
            let a = actual.as_f64().ok_or_else(Failure::unconfirmed)?;
            let b = self.equals.as_f64().ok_or_else(Failure::unconfirmed)?;
            if a.abs() >= (1_u64 << 53) as f64 || b.abs() >= (1_u64 << 53) as f64 {
                return Err(Failure::unconfirmed());
            }
            if a == b {
                return Ok(());
            }
        } else if actual == &self.equals {
            return Ok(());
        }
        if std::mem::discriminant(actual) != std::mem::discriminant(&self.equals) {
            return Err(Failure::unconfirmed());
        }
        let mut hint = (!self.error_path.is_empty())
            .then(|| get(doc, &self.error_path))
            .flatten()
            .and_then(|v| reason(&self.error_path, v))
            .unwrap_or_else(|| "业务回执与成功条件不符".into());
        // An explicit code comparison can carry both the numeric result and
        // a sanitized hint from the separate error field.
        if code_path(&self.path)
            && !hint.starts_with("业务错误码 ")
            && let Some(code) = actual.as_i64().and_then(|n| i32::try_from(n).ok())
        {
            hint = format!("业务错误码 {code}，{hint}");
        }
        Err(Failure::Rejected(format!("目标服务拒绝了消息，{hint}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rule(expected: Value) -> Receipt {
        Receipt {
            path: "code".into(),
            equals: expected,
            error_path: "message".into(),
        }
    }

    #[test]
    fn equivalent_numbers_are_success_and_unsafe_float_comparisons_are_not_retried() {
        assert!(rule(json!(0)).check(&json!({"code":0.0})).is_ok());
        assert!(rule(json!(1.0)).check(&json!({"code":1})).is_ok());
        let rule = rule(json!(9007199254740993_u64));
        assert!(matches!(
            rule.check(&json!({"code":9007199254740992_u64})),
            Err(Failure::Rejected(_))
        ));
        assert!(matches!(
            rule.check(&json!({"code":9007199254740992.0})),
            Err(Failure::Unknown(_))
        ));
    }

    #[test]
    fn arbitrary_numeric_error_text_is_never_treated_as_a_code() {
        for value in [json!(123456789), json!("123456789")] {
            let Err(Failure::Rejected(reason)) =
                rule(json!(0)).check(&json!({"code":403,"message":value}))
            else {
                panic!()
            };
            assert!(reason.contains("403"));
            assert!(!reason.contains("123456789"));
        }
    }
}
