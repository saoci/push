use super::types::*;
use crate::delivery::transport;
use reqwest::{Method, RequestBuilder, Url, header::HeaderMap};
use serde_json::Value;
use std::{collections::HashMap, sync::Mutex};

const MAX_REPLY: usize = 8 * 1024 * 1024;

// This client is scoped to one verified account operation. Cache only pinned
// clients, never credentials, unvalidated redirects or DNS answers across jobs.
pub struct Client {
    fields: Credentials,
    local: bool,
    pool: Mutex<HashMap<String, reqwest::Client>>,
    // A single operation may read, write and read back using the same
    // short-lived GoEdge token or HE session. Never share it across accounts.
    pub(super) session: tokio::sync::OnceCell<String>,
    #[cfg(test)]
    fixture: Option<String>,
}

impl Client {
    pub fn new(fields: Credentials, local: bool) -> Self {
        Self {
            fields,
            local,
            pool: Mutex::default(),
            session: tokio::sync::OnceCell::new(),
            #[cfg(test)]
            fixture: None,
        }
    }
    pub fn get(&self, key: &str) -> &str {
        self.fields.get(key).map(String::as_str).unwrap_or("")
    }
    pub async fn request(&self, method: &str, url: &str) -> DnsResult<RequestBuilder> {
        let parsed = Url::parse(url).map_err(|_| DnsError::Invalid("DNS 接口地址无效"))?;
        #[cfg(test)]
        let parsed = if let Some(addr) = &self.fixture {
            Url::parse(&format!("{}{}", addr, &parsed[url::Position::BeforePath..]))
                .map_err(|_| BAD_REPLY)?
        } else {
            parsed
        };
        let method = Method::from_bytes(method.as_bytes()).map_err(|_| BAD_REPLY)?;
        if !matches!(parsed.scheme(), "http" | "https")
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.fragment().is_some()
            || parsed.host().is_none()
        {
            return Err(DnsError::Invalid("DNS 接口地址无效"));
        }
        // Cloud integrations can't opt into private networking. Only explicit
        // server endpoints configured by the administrator are eligible.
        let private = self.local && !self.get("endpoint").is_empty();
        #[cfg(test)]
        let private = private || self.fixture.is_some();
        let clear = parsed.scheme() == "http";
        if clear && !private {
            return Err(DnsError::Invalid("DNS 接口必须使用 HTTPS"));
        }
        let origin = parsed.origin().ascii_serialization();
        let cached = self
            .pool
            .lock()
            .map_err(|_| DnsError::Unknown("DNS 连接池不可用"))?
            .get(&origin)
            .cloned();
        let http = if let Some(client) = cached {
            client
        } else {
            let client = transport::checked_client(&parsed, private, clear)
                .await
                .map_err(|_| DnsError::Invalid("DNS 接口地址受限或域名解析失败"))?;
            self.pool
                .lock()
                .map_err(|_| DnsError::Unknown("DNS 连接池不可用"))?
                .insert(origin, client.clone());
            client
        };
        Ok(http.request(method, parsed))
    }
}

pub struct Reply {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: String,
}

async fn bounded(req: RequestBuilder) -> DnsResult<(u16, HeaderMap, Vec<u8>)> {
    let mut resp = req.send().await.map_err(|err| {
        if err.is_builder() {
            DnsError::Invalid("DNS 请求参数格式错误")
        } else if err.is_connect() {
            DnsError::Rejected("无法连接 DNS 服务商")
        } else {
            DnsError::Unknown("DNS 请求超时或连接中断，请重新读取记录核对")
        }
    })?;
    let status = resp.status().as_u16();
    match status {
        200..=299 => {}
        401 | 403 => return Err(DnsError::Auth),
        408 | 500..=599 => {
            return Err(DnsError::Unknown(
                "DNS 服务商超时或暂时不可用，请重新读取核对",
            ));
        }
        429 => return Err(DnsError::Rejected("DNS 服务商限流，请稍后重试")),
        409 | 412 => return Err(DnsError::Rejected("远端解析记录冲突，请刷新后重试")),
        _ => return Err(REJECTED),
    }
    if resp.content_length().is_some_and(|n| n > MAX_REPLY as u64) {
        return Err(BAD_REPLY);
    }
    let headers = resp.headers().clone();
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|_| BAD_REPLY)? {
        if body.len() + chunk.len() > MAX_REPLY {
            return Err(BAD_REPLY);
        }
        body.extend_from_slice(&chunk);
    }
    Ok((status, headers, body))
}

pub async fn send(req: RequestBuilder) -> DnsResult<Reply> {
    let (status, headers, body) = bounded(req).await?;
    Ok(Reply {
        status,
        headers,
        body: String::from_utf8(body).map_err(|_| BAD_REPLY)?,
    })
}

// West may return a GBK JSON document even when the HTTP status is 200.
pub async fn west_json(req: RequestBuilder) -> DnsResult<Value> {
    let (_, _, bytes) = bounded(req).await?;
    if let Ok(s) = std::str::from_utf8(&bytes) {
        return serde_json::from_str(s).map_err(|_| BAD_REPLY);
    }
    let s = encoding_rs::GBK
        .decode_without_bom_handling_and_without_replacement(&bytes)
        .ok_or(BAD_REPLY)?;
    serde_json::from_str(&s).map_err(|_| BAD_REPLY)
}

pub async fn json_response(req: RequestBuilder) -> DnsResult<Value> {
    let reply = send(req).await?;
    serde_json::from_str(&reply.body).map_err(|_| BAD_REPLY)
}

#[cfg(test)]
pub mod test {
    use super::*;
    use axum::{Router, body::to_bytes, extract::Request};
    use std::{collections::VecDeque, sync::Arc};
    pub struct Capture {
        pub method: String,
        pub uri: String,
        pub headers: HeaderMap,
        pub body: String,
    }
    pub struct Fixture {
        pub requests: Arc<Mutex<Vec<Capture>>>,
        task: tokio::task::JoinHandle<()>,
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            self.task.abort();
        }
    }
    pub async fn fixture(fields: Credentials, replies: Vec<(u16, String)>) -> (Client, Fixture) {
        let requests = Arc::new(Mutex::new(Vec::<Capture>::new()));
        let seen = requests.clone();
        let responses = Arc::new(Mutex::new(VecDeque::from(replies)));
        let router = Router::new().fallback(move |req: Request| {
            let seen = seen.clone();
            let responses = responses.clone();
            async move {
                let (parts, b) = req.into_parts();
                let body =
                    String::from_utf8(to_bytes(b, MAX_REPLY).await.unwrap().to_vec()).unwrap();
                seen.lock().unwrap().push(Capture {
                    method: parts.method.to_string(),
                    uri: parts.uri.to_string(),
                    headers: parts.headers,
                    body,
                });
                let (status, body) = responses
                    .lock()
                    .unwrap()
                    .pop_front()
                    .expect("unexpected DNS request");
                (
                    axum::http::StatusCode::from_u16(status).unwrap(),
                    [(axum::http::header::SET_COOKIE, "auth=test; Path=/")],
                    body,
                )
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut client = Client::new(fields, false);
        client.fixture = Some(format!("http://{}", listener.local_addr().unwrap()));
        let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        (client, Fixture { requests, task })
    }
}
