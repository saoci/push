//! Static, write-only credentials for a JSON webhook. No message fields are
//! interpolated into its method, destination or headers.
use super::{Delivery, Failure, Receipt, Url, host, transport};
use crate::{Result, invalid};
use reqwest::{
    Method,
    header::{HeaderMap, HeaderName, HeaderValue},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Auth {
    kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    username: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    password: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    token: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Header {
    name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    value: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Http {
    #[serde(default = "post")]
    method: String,
    #[serde(default = "timeout_seconds")]
    timeout_seconds: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    auth: Option<Auth>,
    #[serde(skip_serializing_if = "Option::is_none")]
    headers: Option<Vec<Header>>,
}

fn post() -> String {
    "POST".into()
}

fn timeout_seconds() -> u32 {
    12
}

impl Auth {
    fn validate(&self) -> Result<()> {
        let valid = match self.kind.as_str() {
            "none" => self.token.is_empty() && self.username.is_empty() && self.password.is_empty(),
            "basic" => {
                self.token.is_empty()
                    && (1..=256).contains(&self.username.len())
                    && !self.username.contains(':')
                    && !self.username.chars().any(char::is_control)
                    && (1..=2048).contains(&self.password.len())
                    && !self.password.chars().any(char::is_control)
            }
            "bearer" => {
                self.username.is_empty()
                    && self.password.is_empty()
                    && (1..=2048).contains(&self.token.len())
                    && self.token.bytes().all(|b| b.is_ascii_graphic())
            }
            _ => false,
        };
        if !valid {
            return Err(invalid("请检查 Webhook 认证类型、账号和凭据"));
        }
        Ok(())
    }
}

fn reserved(name: &str) -> bool {
    // Some proxies normalize underscores to hyphens.
    let lower = name.replace('_', "-");
    matches!(
        lower.as_str(),
        "host"
            | "connection"
            | "keep-alive"
            | "upgrade"
            | "trailer"
            | "te"
            | "transfer-encoding"
            | "content-length"
            | "content-type"
            | "content-encoding"
            | "content-range"
            | "accept-encoding"
            | "authorization"
            | "cookie"
            | "set-cookie"
            | "expect"
            | "via"
            | "origin"
            | "referer"
            | "forwarded"
            | "x-forwarded"
            | "x-real-ip"
            | "x-client-ip"
            | "x-host"
            | "true-client-ip"
            | "cf-connecting-ip"
            | "x-rewrite-url"
            | "x-http-method"
            | "x-http-method-override"
            | "x-method-override"
            | "x-url-scheme"
    ) || [
        "proxy-",
        "x-forwarded-",
        "x-original-",
        "x-proxy-",
        "x-envoy-",
        "sec-",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
}

impl Http {
    fn has_auth(&self) -> bool {
        self.auth.as_ref().is_some_and(|auth| auth.kind != "none")
    }

    fn has_headers(&self) -> bool {
        self.headers.as_ref().is_some_and(|list| !list.is_empty())
    }

    pub fn redact(&mut self) {
        if let Some(auth) = &mut self.auth {
            auth.username.clear();
            auth.password.clear();
            auth.token.clear();
        }
        for header in self.headers.iter_mut().flatten() {
            header.value.clear();
        }
    }

    // Blank secret fields may retain a previous value only for the exact
    // same endpoint, authentication scheme and header name.
    pub fn merge(next: Option<Self>, old: Option<Self>, moved: bool) -> Result<Option<Self>> {
        if next
            .as_ref()
            .and_then(|http| http.headers.as_ref())
            .is_some_and(|headers| headers.len() > 16)
        {
            return Err(invalid("Webhook 最多 16 个自定义请求头"));
        }
        let Some(old) = old else { return Ok(next) };
        let moved_error = || invalid("地址已更改，请重新填写或移除认证和自定义请求头");
        let Some(mut next) = next else {
            if moved && (old.has_auth() || old.has_headers()) {
                return Err(moved_error());
            }
            return Ok(Some(old));
        };
        if moved {
            if (old.has_auth()
                && next.auth.as_ref().is_none_or(|a| match a.kind.as_str() {
                    "basic" => a.username.is_empty() || a.password.is_empty(),
                    "bearer" => a.token.is_empty(),
                    _ => false,
                }))
                || (old.has_headers()
                    && next
                        .headers
                        .as_ref()
                        .is_none_or(|h| h.iter().any(|v| v.value.is_empty())))
            {
                return Err(moved_error());
            }
            return Ok(Some(next));
        }

        if let Some(auth) = &mut next.auth {
            if let Some(prior) = old.auth.filter(|v| v.kind == auth.kind) {
                if auth.kind == "basic" {
                    if auth.username.is_empty() {
                        auth.username.clone_from(&prior.username);
                    }
                    if auth.password.is_empty() && auth.username == prior.username {
                        auth.password = prior.password;
                    }
                } else if auth.kind == "bearer" && auth.token.is_empty() {
                    auth.token = prior.token;
                }
            }
        } else {
            next.auth = old.auth;
        }
        if let Some(headers) = &mut next.headers {
            for header in headers.iter_mut().filter(|h| h.value.is_empty()) {
                if let Some(previous) = old
                    .headers
                    .iter()
                    .flatten()
                    .find(|h| h.name.eq_ignore_ascii_case(&header.name))
                {
                    header.value.clone_from(&previous.value);
                }
            }
        } else {
            next.headers = old.headers;
        }
        Ok(Some(next))
    }

    pub fn validate(&self, url: &Url, local: bool) -> Result<(Method, HeaderMap)> {
        let method = match self.method.as_str() {
            "POST" => Method::POST,
            "PUT" => Method::PUT,
            "PATCH" => Method::PATCH,
            _ => return Err(invalid("Webhook 请求方法仅支持 POST、PUT 或 PATCH")),
        };
        if !(1..=30).contains(&self.timeout_seconds) {
            return Err(invalid("Webhook 超时需为 1 至 30 秒"));
        }
        if let Some(auth) = &self.auth {
            auth.validate()?;
        }
        if (self.has_auth() || self.has_headers()) && url.scheme() != "https" {
            let name = host(url);
            let private = name.trim_end_matches('.') == "localhost"
                || name.parse().is_ok_and(transport::private_address);
            if !local || !private {
                return Err(invalid(
                    "携带认证或自定义请求头的 Webhook 需要 HTTPS，明文仅供明确允许的本地地址",
                ));
            }
        }
        let mut map = HeaderMap::new();
        let mut size = 0;
        for header in self.headers.iter().flatten() {
            size += header.name.len() + header.value.len();
            if map.len() >= 16 || size > 8192 {
                return Err(invalid(
                    "Webhook 最多 16 个请求头，名称和值合计不超过 8192 字节",
                ));
            }
            let name = HeaderName::from_bytes(header.name.as_bytes())
                .map_err(|_| invalid("请求头名称格式错误"))?;
            if name.as_str().len() > 64
                || !name
                    .as_str()
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                || reserved(name.as_str())
                || map.contains_key(&name)
            {
                return Err(invalid(
                    "请求头名称重复、无效或由系统管理，请用认证选项设置 Authorization",
                ));
            }
            let mut value =
                HeaderValue::from_str(&header.value).map_err(|_| invalid("请求头值格式错误"))?;
            if !(1..=2048).contains(&value.len())
                || header.value.trim() != header.value
                || !header
                    .value
                    .bytes()
                    .all(|b| b == b' ' || b.is_ascii_graphic())
            {
                return Err(invalid(
                    "请求头值需为 1 至 2048 个可见 ASCII 字符，不含首尾空白",
                ));
            }
            value.set_sensitive(true);
            map.insert(name, value);
        }
        Ok((method, map))
    }

    pub async fn send(
        &self,
        url: Url,
        body: &Value,
        receipt: Option<&Receipt>,
        local: bool,
    ) -> Delivery<()> {
        let (method, headers) = self.validate(&url, local).map_err(|e| Failure::from(e.1))?;
        let private_only = url.scheme() == "http" && (self.has_auth() || !headers.is_empty());
        let deadline = Duration::from_secs(u64::from(self.timeout_seconds));
        let send = async {
            let client = transport::checked_client(&url, local, private_only).await?;
            let mut req = client
                .request(method, url)
                .headers(headers)
                .json(body)
                .timeout(deadline);
            if let Some(auth) = &self.auth {
                req = match auth.kind.as_str() {
                    "basic" => req.basic_auth(&auth.username, Some(&auth.password)),
                    "bearer" => req.bearer_auth(&auth.token),
                    _ => req,
                };
            }
            let response = transport::read(req, receipt.is_some()).await?;
            if let Some(rule) = receipt {
                rule.check(&response)?;
            }
            Ok(())
        };
        tokio::time::timeout(deadline, send)
            .await
            .unwrap_or_else(|_| Err(Failure::Unknown("目标服务超时，结果未知".into())))
    }
}
