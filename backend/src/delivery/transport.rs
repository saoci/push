use super::{Delivery, Failure, Url, host, permitted};
use reqwest::{Client, RequestBuilder, redirect};
use serde_json::Value;
use std::{net::SocketAddr, time::Duration};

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
    let name = host(url);
    let port = url.port_or_known_default().ok_or("端口无效")?;
    let checked = addresses(name, port, local).await?;
    // Use the exact answers we inspected. Do not consult ambient proxies,
    // follow a redirect or automatically replay a non-idempotent POST.
    Client::builder()
        .redirect(redirect::Policy::none())
        .retry(reqwest::retry::never())
        .no_proxy()
        .resolve_to_addrs(name, &checked)
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(12))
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
    // Responses can contain credentials. Never include raw URLs or bodies in errors.
    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|_| Failure::Unknown("读取响应失败".into()))?
    {
        if buf.len() + chunk.len() > 262144 {
            return Err(Failure::Unknown("响应过大".into()));
        }
        buf.extend_from_slice(&chunk)
    }
    serde_json::from_slice(&buf).map_err(|_| Failure::Unknown("响应格式异常".into()))
}
