use crate::{
    Error, Result, Shared, delivery,
    store::{Job, Message},
};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, StatusCode},
    middleware::Next,
    response::Response,
};
use ipnet::IpNet;
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{Notify, watch};

pub struct Runtime {
    pub clients: delivery::socket::Clients,
    pub tokens: delivery::apps::Tokens,
    pub stop: watch::Sender<bool>,
    pub events: watch::Sender<u64>,
    pub monitor_events: watch::Sender<u64>,
    pub wake: Arc<Notify>,
    pub rpm: AtomicU32,
    trusted_proxies: Vec<IpNet>,
    limits: Limiter<(IpAddr, u8)>,
}
impl Default for Runtime {
    fn default() -> Self {
        Self {
            events: watch::channel(0).0,
            monitor_events: watch::channel(0).0,
            tokens: Default::default(),
            clients: Default::default(),
            stop: watch::channel(false).0,
            wake: Arc::new(Notify::new()),
            rpm: AtomicU32::new(120),
            trusted_proxies: Vec::new(),
            limits: Limiter::default(),
        }
    }
}
impl Runtime {
    pub fn monitor_changed(&self) {
        self.monitor_events.send_modify(|v| *v = v.wrapping_add(1));
    }
    pub fn changed(&self) {
        self.events.send_modify(|v| *v = v.wrapping_add(1));
    }
    pub fn with_proxies(input: &str) -> std::result::Result<Self, &'static str> {
        let mut runtime = Self::default();
        if !input.trim().is_empty() {
            for raw in input.split(',').map(str::trim) {
                let net = raw
                    .parse::<IpNet>()
                    .or_else(|_| {
                        raw.parse::<IpAddr>()
                            .map(|ip| IpNet::from(ip.to_canonical()))
                    })
                    .map_err(|_| "TRUSTED_PROXIES 需要使用逗号分隔 IP 或 CIDR")?;
                if net.prefix_len() == 0 || net.addr() != net.network() {
                    return Err("TRUSTED_PROXIES 请指定明确的代理地址或网段");
                }
                runtime.trusted_proxies.push(net);
            }
        }
        Ok(runtime)
    }

    pub(crate) fn source_ip(&self, peer: IpAddr, headers: &HeaderMap) -> IpAddr {
        let peer = peer.to_canonical();
        let trusted = |ip: &IpAddr| self.trusted_proxies.iter().any(|net| net.contains(ip));
        if !trusted(&peer) {
            return peer;
        }
        // Multiple XFF headers form one ordered list. Never look beyond
        // the first address not belonging to an explicitly trusted hop.
        let mut hops = 0;
        for header in headers.get_all("x-forwarded-for").iter().rev() {
            let Ok(value) = header.to_str() else {
                return peer;
            };
            for item in value.rsplit(',') {
                hops += 1;
                if hops > 32 {
                    return peer;
                }
                let Ok(ip) = item.trim().parse::<IpAddr>() else {
                    return peer;
                };
                let ip = ip.to_canonical();
                if !trusted(&ip) {
                    return ip;
                }
            }
        }
        peer
    }
}

// The DB worker charges only authenticated credentials. Source limits also
// cover malformed and unauthenticated attempts before the request is parsed.
pub struct Limiter<K>(Mutex<Windows<K>>);
struct Windows<K> {
    entries: HashMap<K, (Instant, u32)>,
    swept: Instant,
}
impl<K> Default for Limiter<K> {
    fn default() -> Self {
        Self(Mutex::new(Windows {
            entries: HashMap::new(),
            swept: Instant::now(),
        }))
    }
}

impl<K: Eq + std::hash::Hash> Limiter<K> {
    pub fn check(&self, key: K, max: u32) -> Result<()> {
        let mut state = self
            .0
            .lock()
            .map_err(|_| crate::internal("请求限流状态不可用"))?;
        let now = Instant::now();
        if state.swept.elapsed().as_secs() >= 60 {
            state
                .entries
                .retain(|_, (since, _)| since.elapsed().as_secs() < 60);
            state.swept = now;
        }
        let full = || Error(StatusCode::TOO_MANY_REQUESTS, "请求过于频繁，请稍后重试");
        if state.entries.len() >= 65536 && !state.entries.contains_key(&key) {
            return Err(full());
        }
        let (since, used) = state.entries.entry(key).or_insert((now, 0));
        if since.elapsed().as_secs() >= 60 {
            *since = now;
            *used = 0
        }
        if *used >= max {
            return Err(full());
        }
        *used += 1;
        Ok(())
    }
}

pub async fn throttle(State(app): State<Shared>, req: Request, next: Next) -> Result<Response> {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| app.runtime.source_ip(c.0.ip(), req.headers()))
        .unwrap_or(Ipv4Addr::LOCALHOST.into());
    let path = req.uri().path();
    let (bucket, max) = if path == "/api/session" && req.method() == "POST" {
        (1, 15)
    } else if path == crate::api::github::CALLBACK
        || (path == "/api/auth/github" || path == "/api/settings/github") && req.method() == "POST"
    {
        (4, 30)
    } else if path.starts_with("/heartbeat/") {
        (5, app.runtime.rpm.load(Ordering::Relaxed))
    } else if path == "/api/status" || path.starts_with("/api/status/") {
        (6, 60)
    } else if path == "/push"
        || (path.starts_with("/api/message/") && path.ends_with("/retry"))
        || path.starts_with("/push/")
        || path.ends_with(".send")
        || path.starts_with("/webhook/")
    {
        (2, app.runtime.rpm.load(Ordering::Relaxed))
    } else if path == "/api/auth/github"
        || path == "/api/site" && req.method() == "GET"
        || path.starts_with("/api/register_client/")
        || path.starts_with("/api/message/status/")
        || path.starts_with("/message/")
    {
        (3, 300)
    } else {
        return Ok(next.run(req).await);
    };
    app.runtime.limits.check((peer, bucket), max)?;
    Ok(next.run(req).await)
}

pub async fn execute(app: &Shared, job: Job) -> Result<Message> {
    let mut m = job.message;
    let started = Instant::now();
    let err = if job.channel.enabled {
        delivery::send(app, &job.channel, &m).await
    } else {
        Some("通道已停用".into())
    };
    m.duration_ms = Some(started.elapsed().as_millis() as i64);
    let msg = app.db.finish(m, err).await?;
    app.runtime.changed();
    Ok(msg)
}

pub async fn start(app: &Shared) -> Result<()> {
    let cfg = app.db.settings().await?;
    app.runtime.rpm.store(cfg.rpm, Ordering::Relaxed);
    app.db.prune().await?;
    app.db
        .run(async |db| crate::store::monitors::transitions(db).await)
        .await?;
    crate::monitor::start(app);
    crate::store::dns::start_worker(app);
    crate::dns::start_watch(app);
    crate::dns::registration::start(app);
    for _ in 0..4 {
        let weak = Arc::downgrade(app);
        let wake = app.runtime.wake.clone();
        let mut stop = app.runtime.stop.subscribe();
        tokio::spawn(async move {
            while !*stop.borrow() {
                // Register before querying to avoid losing a wakeup between
                // the empty queue result and waiting for the next job.
                let ready = wake.notified();
                tokio::pin!(ready);
                ready.as_mut().enable();
                let Some(state) = weak.upgrade() else { break };
                let job = state.db.claim().await;
                if let Ok(Some(job)) = job {
                    state.runtime.changed();
                    if execute(&state, job).await.is_err() {
                        eprintln!("Could not store delivery outcome");
                    }
                    continue;
                }
                drop(state);
                let delay = if job.is_err() { 1 } else { 30 };
                tokio::select! {
                    _ = stop.changed() => break,
                    _ = ready => (),
                    _ = tokio::time::sleep(Duration::from_secs(delay)) => (),
                }
            }
        });
    }
    let weak = Arc::downgrade(app);
    let mut stop = app.runtime.stop.subscribe();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = stop.changed() => break,
                _ = tokio::time::sleep(Duration::from_secs(3600)) => (),
            }
            let Some(state) = weak.upgrade() else { break };
            if state.db.prune().await.is_ok_and(|n| n > 0) {
                state.runtime.changed()
            }
        }
    });
    Ok(())
}
