use crate::{
    Error, Result, Shared, delivery,
    store::{Job, Message},
};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::StatusCode,
    middleware::Next,
    response::Response,
};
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
    pub wake: Arc<Notify>,
    pub rpm: AtomicU32,
    limits: Mutex<HashMap<(IpAddr, u8), (Instant, u32)>>,
}
impl Default for Runtime {
    fn default() -> Self {
        Self {
            events: watch::channel(0).0,
            tokens: Default::default(),
            clients: Default::default(),
            stop: watch::channel(false).0,
            wake: Arc::new(Notify::new()),
            rpm: AtomicU32::new(120),
            limits: Mutex::default(),
        }
    }
}
impl Runtime {
    pub fn changed(&self) {
        self.events.send_modify(|v| *v = v.wrapping_add(1));
    }
    fn check(&self, ip: IpAddr, bucket: u8, max: u32) -> Result<()> {
        let mut limits = self.limits.lock().unwrap();
        let now = Instant::now();
        if limits.len() > 4096 {
            limits.retain(|_, (since, _)| since.elapsed().as_secs() < 60)
        }
        let (since, used) = limits.entry((ip, bucket)).or_insert((now, 0));
        if since.elapsed().as_secs() >= 60 {
            *since = now;
            *used = 0
        }
        if *used >= max {
            return Err(Error(
                StatusCode::TOO_MANY_REQUESTS,
                "请求过于频繁，请稍后重试",
            ));
        }
        *used += 1;
        Ok(())
    }
}

// The service binds only to loopback. Do not trust caller-supplied proxy headers.
pub async fn throttle(State(app): State<Shared>, req: Request, next: Next) -> Result<Response> {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip())
        .unwrap_or(Ipv4Addr::LOCALHOST.into());
    let path = req.uri().path();
    let (bucket, max) = if path == "/api/session" && req.method() == "POST" {
        (1, 15)
    } else if path == crate::api::github::CALLBACK
        || (path == "/api/auth/github" || path == "/api/settings/github") && req.method() == "POST"
    {
        (4, 30)
    } else if path == "/push"
        || (path.starts_with("/api/message/") && path.ends_with("/retry"))
        || path.starts_with("/push/")
        || path.ends_with(".send")
        || path.starts_with("/webhook/")
    {
        (2, app.runtime.rpm.load(Ordering::Relaxed))
    } else if path == "/api/auth/github"
        || path.starts_with("/api/register_client/")
        || path.starts_with("/api/message/status/")
        || path.starts_with("/message/")
    {
        (3, 300)
    } else {
        return Ok(next.run(req).await);
    };
    app.runtime.check(peer, bucket, max)?;
    Ok(next.run(req).await)
}

pub async fn execute(app: &Shared, job: Job) -> Result<Message> {
    let m = job.message;
    let err = if job.channel.enabled {
        delivery::send(app, &job.channel, &m).await
    } else {
        Some("通道已停用".into())
    };
    let msg = app.db.finish(m, err).await?;
    app.runtime.changed();
    Ok(msg)
}

pub async fn start(app: &Shared) -> Result<()> {
    let cfg = app.db.settings().await?;
    app.runtime.rpm.store(cfg.rpm, Ordering::Relaxed);
    app.db.prune().await?;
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
