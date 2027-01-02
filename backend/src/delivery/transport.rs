use super::{Delivery, Failure, Url, host, permitted};
use reqwest::{Client, RequestBuilder, redirect};
use serde_json::Value;
use std::{
    net::{IpAddr, SocketAddr},
    time::Duration,
};

pub(super) fn private_address(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local(),
    }
}

pub async fn addresses(name: &str, port: u16, local: bool) -> Delivery<Vec<SocketAddr>> {
    let addresses = tokio::net::lookup_host((name, port))
        .await
        .map_err(|_| "域名解析失败")?
        .collect::<Vec<_>>();
    if addresses.is_empty() || addresses.iter().any(|a| !permitted(a.ip(), local)) {
        return Err("目标地址不允许访问".into());
    }
    Ok(addresses)
}

pub async fn client(url: &Url, local: bool) -> Delivery<Client> {
    checked_client(url, local, false).await
}

pub(crate) async fn checked_client(url: &Url, local: bool, private_only: bool) -> Delivery<Client> {
    pinned_client(url, local, private_only, http_builder()).await
}

fn http_builder() -> reqwest::ClientBuilder {
    Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(12))
}

// Alternate DNS answers must pass the same public-address policy as system DNS.
pub(crate) fn public_https_get(url: &Url, answers: &[SocketAddr]) -> Delivery<RequestBuilder> {
    let name = url.domain().ok_or("目标域名无效")?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || answers.is_empty()
        || answers.iter().any(|a| !permitted(a.ip(), false))
    {
        return Err("目标地址不允许访问".into());
    }
    Ok(pin(http_builder(), name, answers)?.get(url.clone()))
}

pub async fn probe_client(
    url: &Url,
    local: bool,
    tls_info: bool,
    timeout: Duration,
) -> Delivery<Client> {
    let builder = Client::builder()
        .tls_info(tls_info)
        .connect_timeout(timeout)
        .timeout(timeout);
    pinned_client(url, local, false, builder).await
}

async fn pinned_client(
    url: &Url,
    local: bool,
    private_only: bool,
    builder: reqwest::ClientBuilder,
) -> Delivery<Client> {
    let name = host(url);
    let port = url.port_or_known_default().ok_or("端口无效")?;
    let checked = addresses(name, port, local).await?;
    if private_only && checked.iter().any(|socket| !private_address(socket.ip())) {
        return Err("明文请求携带凭证时仅允许本地地址".into());
    }
    pin(builder, name, &checked)
}

fn pin(builder: reqwest::ClientBuilder, name: &str, checked: &[SocketAddr]) -> Delivery<Client> {
    // Use the exact answers we inspected. Do not consult ambient proxies,
    // follow a redirect or automatically replay the request.
    builder
        .redirect(redirect::Policy::none())
        .retry(reqwest::retry::never())
        .no_proxy()
        .resolve_to_addrs(name, checked)
        .build()
        .map_err(|_| "无法创建连接".into())
}
pub async fn post(url: Url, body: &Value, local: bool) -> Delivery<RequestBuilder> {
    Ok(client(&url, local).await?.post(url).json(body))
}
pub fn url(s: &str) -> Delivery<Url> {
    Url::parse(s).map_err(|_| "通道地址无效".into())
}
pub async fn get(url: Url) -> Delivery<Value> {
    read(client(&url, false).await?.get(url), true).await
}

pub async fn read(req: RequestBuilder, json: bool) -> Delivery<Value> {
    read_for(req, json, "").await
}

pub async fn read_for(req: RequestBuilder, json: bool, kind: &str) -> Delivery<Value> {
    let mut resp = req.send().await.map_err(|e| {
        if e.is_timeout() {
            Failure::Unknown("目标服务超时，结果未知".into())
        } else if e.is_connect() {
            Failure::from("无法连接到目标服务")
        } else {
            Failure::Unknown("与目标服务的连接中断，结果未知".into())
        }
    })?;
    if !resp.status().is_success() {
        let code = resp.status().as_u16();
        let reason = format!("目标服务返回 HTTP {code}");
        // An explicit rejection stays a rejection even if its error body is
        // absent, malformed or slow. An ambiguous status is never retried.
        if resp.status().is_client_error()
            && !matches!(code, 408 | 409 | 429)
            && !matches!(kind, "" | "webhook")
            && let Ok(Ok(reply)) =
                tokio::time::timeout(Duration::from_millis(500), read_json(&mut resp)).await
            && super::diagnostics::code(kind, &reply).is_some()
        {
            return Err(super::diagnostics::rejection(kind, &reply));
        }
        return Err(
            if resp.status().is_client_error() && !matches!(code, 408 | 409) {
                Failure::Rejected(reason)
            } else {
                Failure::Unknown(reason)
            },
        );
    }
    if !json {
        return Ok(Value::Null);
    }
    read_json(&mut resp).await
}

async fn read_json(resp: &mut reqwest::Response) -> Delivery<Value> {
    let buf = read_limited(resp, 262144).await?;
    serde_json::from_slice(&buf).map_err(|_| Failure::Unknown("响应格式异常".into()))
}

pub async fn read_limited(resp: &mut reqwest::Response, limit: usize) -> Delivery<Vec<u8>> {
    // Responses can contain credentials. Never include raw URLs or bodies in errors.
    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|_| Failure::Unknown("读取响应失败".into()))?
    {
        if buf.len() + chunk.len() > limit {
            return Err(Failure::Unknown("响应过大".into()));
        }
        buf.extend_from_slice(&chunk)
    }
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, http::StatusCode, routing::post};
    use std::net::Ipv4Addr;

    #[tokio::test]
    async fn provider_rejection_is_redacted_and_ambiguous_http_status_wins_over_body() {
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        async fn refuse(
            axum::extract::Path(status): axum::extract::Path<u16>,
        ) -> (StatusCode, Json<Value>) {
            let reply = serde_json::json!({
                "ok":false,"error_code":400,"description":"chat not found: private-user; token=secret"
            });
            (StatusCode::from_u16(status).unwrap(), Json(reply))
        }
        let service = Router::new().route("/{status}", post(refuse));
        let task = tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
        let client = client(&url(&base).unwrap(), true).await.unwrap();
        for status in [400, 408, 409, 429, 500] {
            let result = read_for(client.post(format!("{base}/{status}")), true, "telegram").await;
            let error = match result {
                Err(Failure::Rejected(error)) if status == 400 || status == 429 => error,
                Err(Failure::Unknown(error)) if matches!(status, 408 | 409 | 500) => error,
                _ => panic!("unexpected classification for {status}"),
            };
            assert!(!error.contains("secret") && !error.contains("private"));
            if status == 400 {
                assert!(error.contains("未找到会话") && error.contains("平台错误码 400"));
            } else {
                assert_eq!(error, format!("目标服务返回 HTTP {status}"));
            }
        }
        task.abort();
    }
}
