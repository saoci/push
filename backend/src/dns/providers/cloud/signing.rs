use super::*;
use std::collections::BTreeMap;

/// Only lowercase header names and static provider hosts are accepted. Serialize
/// the payload exactly once. Neither form-url-encoding nor reqwest's query
/// encoder is compatible with the canonical %20 required in these APIs.
pub(super) struct Request {
    method: &'static str,
    path: String,
    query: String,
    body: String,
    headers: BTreeMap<&'static str, String>,
}

impl Request {
    pub fn new(method: &'static str, host: &'static str, path: &str, params: &Value) -> Self {
        let mut query = Vec::new();
        if let Some(params) = params.as_object() {
            for (key, value) in params {
                if !value.is_null() {
                    query.push(format!("{}={}", escape(key), escape(&text(value))));
                }
            }
            query.sort();
        }
        Self {
            method,
            path: path.into(),
            query: query.join("&"),
            body: String::new(),
            headers: BTreeMap::from([("host", host.to_string())]),
        }
    }

    pub fn header(&mut self, name: &'static str, value: impl ToString) {
        self.headers.insert(name, value.to_string());
    }

    pub fn json(&mut self, value: &Value) {
        self.body = value.to_string();
        self.header("content-type", "application/json");
    }

    pub fn body_hash(&self) -> String {
        sha256(&self.body)
    }

    fn names(&self) -> String {
        self.headers.keys().copied().collect::<Vec<_>>().join(";")
    }

    fn canonical(&self) -> String {
        let mut s = format!("{}\n{}\n{}\n", self.method, self.path, self.query);
        for (key, value) in &self.headers {
            s.push_str(&format!("{key}:{}\n", value.trim()));
        }
        s.push_str(&format!("\n{}\n{}", self.names(), self.body_hash()));
        sha256(s)
    }

    pub fn acs3(&self, c: &Client) -> String {
        let to_sign = format!("ACS3-HMAC-SHA256\n{}", self.canonical());
        let signature = hex::encode(hmac256(c.get("access_key_secret"), to_sign));
        format!(
            "ACS3-HMAC-SHA256 Credential={},SignedHeaders={},Signature={signature}",
            c.get("access_key_id"),
            self.names()
        )
    }

    /// Tencent TC3, JDCLOUD2 and Volcengine have the same scoped signing
    /// algorithm. The date format, secret prefix and service scope differ.
    pub fn scoped(
        &self,
        algorithm: &str,
        key_id: &str,
        secret: &str,
        timestamp: &str,
        scope: &str,
    ) -> String {
        let key = scope.split('/').fold(secret.as_bytes().to_vec(), hmac256);
        let to_sign = format!("{algorithm}\n{timestamp}\n{scope}\n{}", self.canonical());
        let signature = hex::encode(hmac256(key, to_sign));
        format!(
            "{algorithm} Credential={key_id}/{scope}, SignedHeaders={}, Signature={signature}",
            self.names()
        )
    }

    pub fn bce(&self, c: &Client, date: &str) -> String {
        let prefix = format!("bce-auth-v1/{}/{date}/1800", c.get("access_key_id"));
        let key = hex::encode(hmac256(c.get("access_key_secret"), &prefix));
        let headers = self
            .headers
            .iter()
            .map(|(k, v)| format!("{k}:{}", escape(v.trim())))
            .collect::<Vec<_>>()
            .join("\n");
        let canonical = format!("{}\n{}\n{}\n{headers}", self.method, self.path, self.query);
        let signature = hex::encode(hmac256(key, canonical));
        format!("{prefix}/{}/{signature}", self.names())
    }

    pub async fn build(
        self,
        c: &Client,
        authorization: String,
    ) -> DnsResult<reqwest::RequestBuilder> {
        let mut url = format!("https://{}{}", self.headers["host"], self.path);
        if !self.query.is_empty() {
            url.push('?');
            url.push_str(&self.query);
        }
        let mut req = c
            .request(self.method, &url)
            .await?
            .header("authorization", authorization);
        for (key, value) in self.headers {
            req = req.header(key, value);
        }
        Ok(req.body(self.body))
    }
}
