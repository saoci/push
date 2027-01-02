//! Public registry lookups never use a provider's credentials or private-network opt-in.
use super::transport::json_response;
use crate::{
    Error, Result, Shared,
    delivery::transport,
    invalid,
    store::{
        dns::{self as db, ZoneRow},
        now,
    },
};
use axum::http::StatusCode;
use futures_util::{StreamExt, future::BoxFuture, stream};
use reqwest::{RequestBuilder, Url};
use serde_json::Value;
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{sync::Mutex, time::timeout};

const BOOTSTRAP: &str = "https://data.iana.org/rdap/dns.json";
const UNAVAILABLE: Error = Error(StatusCode::BAD_GATEWAY, "注册信息查询失败，请稍后重试");
const RESOLUTION: Error = Error(
    StatusCode::BAD_GATEWAY,
    "无法解析注册局地址或目标网络受限，请检查服务器 DNS 设置",
);
static DIRECTORY: Mutex<Option<(Instant, Value)>> = Mutex::const_new(None);

fn server(directory: &Value, name: &str) -> Result<String> {
    let services = directory["services"].as_array().ok_or(UNAVAILABLE)?;
    let mut best = None;
    let mut longest = 0;
    for service in services {
        let Some(suffixes) = service[0].as_array() else {
            continue;
        };
        for suffix in suffixes.iter().filter_map(Value::as_str) {
            if suffix.len() <= longest
                || !name.strip_suffix(suffix).is_some_and(|p| p.ends_with('.'))
            {
                continue;
            }
            if let Some(base) = service[1].as_array().and_then(|urls| {
                urls.iter()
                    .filter_map(Value::as_str)
                    .find(|s| s.starts_with("https://"))
            }) {
                longest = suffix.len();
                best = Some(format!("{}/domain/{name}", base.trim_end_matches('/')));
            }
        }
    }
    best.ok_or_else(|| invalid("该域名后缀暂未提供公开 RDAP 查询"))
}

fn synthetic_only(answers: &[SocketAddr]) -> bool {
    !answers.is_empty()
        && answers.iter().all(|a| match a.ip().to_canonical() {
            IpAddr::V4(ip) => matches!(ip.octets(), [198, 18 | 19, _, _]),
            IpAddr::V6(_) => false,
        })
}

fn public_answers(name: &str, port: u16, reply: &Value) -> Result<Vec<SocketAddr>> {
    let question = &reply["Question"][0];
    if reply["Status"] != 0
        || reply["TC"] != false
        || question["type"] != 1
        || !question["name"]
            .as_str()
            .is_some_and(|q| q.trim_end_matches('.').eq_ignore_ascii_case(name))
    {
        return Err(RESOLUTION);
    }
    reply["Answer"]
        .as_array()
        .ok_or(RESOLUTION)?
        .iter()
        .filter(|answer| answer["type"] == 1)
        .map(|answer| {
            let ip = answer["data"]
                .as_str()
                .ok_or(RESOLUTION)?
                .parse::<Ipv4Addr>()
                .map_err(|_| RESOLUTION)?;
            Ok(SocketAddr::new(ip.into(), port))
        })
        .collect()
}

// Some local resolvers synthesize 198.18.0.0/15 for every public hostname.
// Do not connect to it. Only resolve the IANA/registry host, never the managed domain.
async fn registry_request(raw: &str) -> Result<RequestBuilder> {
    let url = Url::parse(raw).map_err(|_| RESOLUTION)?;
    let name = url.domain().ok_or(RESOLUTION)?;
    let port = url.port_or_known_default().ok_or(RESOLUTION)?;
    let mut answers = tokio::net::lookup_host((name, port))
        .await
        .map_err(|_| RESOLUTION)?
        .collect::<Vec<_>>();
    if synthetic_only(&answers) {
        answers = resolve_public(name, port).await?;
    }
    transport::public_https_get(&url, &answers).map_err(|_| RESOLUTION)
}

async fn resolve_public(name: &str, port: u16) -> Result<Vec<SocketAddr>> {
    let resolver = Url::parse("https://1.1.1.1/dns-query").map_err(|_| RESOLUTION)?;
    let req = transport::client(&resolver, false)
        .await
        .map_err(|_| RESOLUTION)?
        .get(resolver)
        .query(&[("name", name), ("type", "A")])
        .header("Accept", "application/dns-json")
        .timeout(Duration::from_secs(4));
    let reply = transport::read(req, true).await.map_err(|_| RESOLUTION)?;
    public_answers(name, port, &reply)
}

async fn fetch(req: RequestBuilder) -> Result<Value> {
    let req = req
        .header("Accept", "application/rdap+json, application/json")
        .header("User-Agent", concat!("Gateway/", env!("CARGO_PKG_VERSION")));
    json_response(req).await.map_err(|_| UNAVAILABLE)
}

async fn lookup(
    request: impl AsyncFn(&str) -> Result<RequestBuilder>,
    name: &str,
    directory: &Mutex<Option<(Instant, Value)>>,
) -> Result<(Option<i64>, Option<i64>)> {
    if !name.contains('.') || name.contains('_') || name.parse::<std::net::IpAddr>().is_ok() {
        return Err(invalid("请查询公开注册的域名"));
    }
    let url = {
        let mut cached = directory.lock().await;
        if cached
            .as_ref()
            .is_none_or(|(at, _)| at.elapsed() >= Duration::from_secs(86_400))
        {
            let data = fetch(request(BOOTSTRAP).await?).await?;
            if !data["services"].is_array() {
                return Err(UNAVAILABLE);
            }
            *cached = Some((Instant::now(), data));
        }
        server(&cached.as_ref().ok_or(UNAVAILABLE)?.1, name)?
    };
    let data = fetch(request(&url).await?).await?;
    if !data["ldhName"]
        .as_str()
        .is_some_and(|n| n.trim_end_matches('.').eq_ignore_ascii_case(name))
    {
        return Err(invalid("未找到对应域名的注册信息，请核对是否为注册主域名"));
    }
    let date = |action: &str| {
        data["events"]
            .as_array()?
            .iter()
            .filter(|e| e["eventAction"] == action)
            .find_map(|e| {
                chrono::DateTime::parse_from_rfc3339(e["eventDate"].as_str()?)
                    .ok()
                    .map(|d| d.timestamp())
            })
    };
    let registered = date("registration");
    let expires = date("expiration").or_else(|| date("registrar expiration"));
    if registered.is_none() && expires.is_none() {
        return Err(invalid("注册局未公开注册或到期时间"));
    }
    if registered
        .zip(expires)
        .is_some_and(|(start, end)| start >= end)
    {
        return Err(UNAVAILABLE);
    }
    Ok((registered, expires))
}

pub async fn refresh(app: &Shared, id: i64) -> Result<ZoneRow> {
    let zone = app.db.read(async |tx| db::zone(tx, id).await).await?;
    refresh_zone(app, &zone).await
}

pub type Lookup = fn(&str) -> BoxFuture<'_, Result<(Option<i64>, Option<i64>)>>;

pub(super) fn dates(name: &str) -> BoxFuture<'_, Result<(Option<i64>, Option<i64>)>> {
    Box::pin(lookup(registry_request, name, &DIRECTORY))
}

async fn refresh_zone(app: &Shared, zone: &ZoneRow) -> Result<ZoneRow> {
    let (registered, expires) = timeout(
        Duration::from_secs(20),
        (app.dns.registry_lookup)(&zone.name),
    )
    .await
    .map_err(|_| UNAVAILABLE)??;
    if expires.is_none() && zone.expires_at.is_some() {
        return Err(invalid("注册局未公开到期时间，已保留原有日期"));
    }
    app.db
        .run(async |tx| db::expiry::save_dates(tx, zone, registered, expires, false).await)
        .await
}

pub async fn queue(app: &Shared, ids: &[i64]) -> Result<u64> {
    let queued = app
        .db
        .run(async |tx| db::expiry::queue(tx, ids).await)
        .await?;
    if queued > 0 {
        app.dns.registry_wake.notify_one();
    }
    Ok(queued)
}

async fn process_batch(app: &Shared) -> Result<bool> {
    let zones = app
        .db
        .read(async |tx| db::expiry::pending(tx).await)
        .await?;
    if zones.is_empty() {
        return Ok(false);
    }
    stream::iter(zones)
        .for_each_concurrent(3, |zone| async move {
            if let Err(error) = refresh_zone(app, &zone).await
                && app
                    .db
                    .run(async |tx| db::expiry::failed(tx, &zone, error.1).await)
                    .await
                    .is_err()
            {
                eprintln!("DNS 域名 {} 查询状态保存失败", zone.id);
            }
        })
        .await;
    Ok(true)
}

fn start_queue(app: &Shared) {
    let mut stop = app.runtime.stop.subscribe();
    let wake = app.dns.registry_wake.clone();
    let weak = Arc::downgrade(app);
    tokio::spawn(async move {
        while !*stop.borrow() {
            let Some(app) = weak.upgrade() else { break };
            let result = tokio::select! {
                _ = stop.changed() => break,
                result = process_batch(&app) => result,
            };
            drop(app);
            match result {
                Ok(false) => tokio::select! {
                    _ = stop.changed() => break,
                    _ = wake.notified() => (),
                    _ = tokio::time::sleep(Duration::from_secs(60)) => (),
                },
                result => {
                    if result.is_err() {
                        eprintln!("无法读取 DNS 注册信息查询队列");
                    }
                    tokio::select! {
                        _ = stop.changed() => break,
                        _ = tokio::time::sleep(Duration::from_secs(if result.is_err() { 10 } else { 1 })) => (),
                    }
                }
            }
        }
    });
}

async fn check(app: &Shared) -> Result<()> {
    let ids = app.db.run(async |tx| db::expiry::due(tx).await).await?;
    for id in ids {
        let Ok(zone) = app.db.read(async |tx| db::zone(tx, id).await).await else {
            continue;
        };
        if zone.expiry_notify
            && !zone.manual_dates
            && !zone.rdap_pending
            && refresh_zone(app, &zone).await.is_err()
        {
            eprintln!("DNS 域名 {id} 注册时间刷新失败");
        }
    }
    app.db
        .run(async |tx| db::expiry::enqueue(tx, now()).await)
        .await
}

pub fn start(app: &Shared) {
    start_queue(app);
    let mut stop = app.runtime.stop.subscribe();
    let weak = Arc::downgrade(app);
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = stop.changed() => break,
                _ = tokio::time::sleep(Duration::from_secs(60)) => {}
            }
            let Some(app) = weak.upgrade() else { break };
            tokio::select! {
                _ = stop.changed() => break,
                result = check(&app) => if result.is_err() { eprintln!("无法处理域名到期提醒"); }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dns::{Credentials, transport::test::fixture};
    use serde_json::json;

    #[test]
    fn only_synthetic_registry_answers_trigger_public_resolution() {
        let fake = "198.18.18.52:443".parse().unwrap();
        assert!(synthetic_only(&[
            fake,
            "198.19.255.255:443".parse().unwrap()
        ]));
        assert!(!synthetic_only(&[]));
        for other in ["127.0.0.1:443", "10.1.2.3:443", "1.1.1.1:443", "[::1]:443"] {
            let other = other.parse().unwrap();
            assert!(!synthetic_only(&[other]));
            assert!(!synthetic_only(&[other, fake]));
        }
    }

    #[tokio::test]
    async fn registry_dns_answers_are_checked_before_pinning_with_original_tls_name() {
        let url = Url::parse(BOOTSTRAP).unwrap();
        let name = url.domain().unwrap();
        let mut reply = json!({
            "Status":0, "TC":false, "Question":[{"name":"data.iana.org.","type":1}],
            "Answer":[{"type":5,"data":"cdn.example."},{"type":1,"data":"104.18.25.232"}]
        });
        let answers = public_answers(name, 443, &reply).unwrap();
        assert_eq!(
            answers,
            ["104.18.25.232:443".parse::<SocketAddr>().unwrap()]
        );
        let req = transport::public_https_get(&url, &answers)
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(req.url(), &url);
        assert!(public_answers("other.org", 443, &reply).is_err());
        assert!(transport::public_https_get(&url, &[]).is_err());
        for ip in ["198.18.18.52", "127.0.0.1", "10.0.0.1", "169.254.169.254"] {
            let mut mixed = answers.clone();
            mixed.push(SocketAddr::new(ip.parse().unwrap(), 443));
            assert!(transport::public_https_get(&url, &mixed).is_err());
        }
        reply["TC"] = json!(true);
        assert!(public_answers(name, 443, &reply).is_err());
    }

    #[tokio::test]
    async fn registry_matches_exact_domain_and_parses_timezone() {
        let directory =
            json!({"services":[[["org"],["http://insecure/","https://registry.example/rdap/"]]]});
        assert!(server(&directory, "badorg").is_err());
        let response = json!({"ldhName":"EXAMPLE.ORG","events":[
            {"eventAction":"registration","eventDate":"2020-01-01T08:00:00+08:00"},
            {"eventAction":"expiration","eventDate":"2030-01-01T00:00:00Z"}
        ]});
        let (client, server) = fixture(
            Credentials::new(),
            vec![
                (200, directory.to_string()),
                (200, response.to_string()),
                (200, response.to_string()),
            ],
        )
        .await;
        let request = async |url: &str| client.request("GET", url).await.map_err(|_| RESOLUTION);
        let cache = Mutex::new(None);
        assert_eq!(
            lookup(&request, "example.org", &cache).await.unwrap(),
            (Some(1577836800), Some(1893456000))
        );
        assert!(lookup(&request, "other.org", &cache).await.is_err());
        let sent = server.requests.lock().unwrap();
        assert_eq!(sent.len(), 3);
        assert_eq!(sent[1].uri, "/rdap/domain/example.org");
    }
}
