use crate::{
    Error, Result, Shared,
    delivery::{self, transport},
    runtime,
    store::monitors::{self, Config, Kind},
};
use axum::http::StatusCode;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    net::TcpStream,
    time::{sleep, timeout},
};

mod response;
pub use response::ResponseCheck;

fn message(e: delivery::Failure) -> String {
    match e {
        delivery::Failure::Rejected(s)
        | delivery::Failure::Unknown(s)
        | delivery::Failure::Partial(s) => s,
    }
}

async fn probe(
    cfg: &Config,
    local: bool,
    cert_expires_at: &mut Option<i64>,
) -> std::result::Result<(), String> {
    *cert_expires_at = None;
    match cfg.kind {
        Kind::Http => {
            let url = delivery::endpoint(&cfg.target, local).map_err(|e| e.1)?;
            let client = transport::probe_client(
                &url,
                local,
                cfg.cert_days > 0,
                Duration::from_secs(cfg.timeout as u64),
            )
            .await
            .map_err(message)?;
            let mut resp = client.get(url).send().await.map_err(|e| {
                if e.is_timeout() {
                    "请求超时"
                } else {
                    "HTTP 连接失败"
                }
            })?;
            // Read the leaf of this verified connection even on a non-2xx response.
            if cfg.cert_days > 0 {
                *cert_expires_at = resp
                    .extensions()
                    .get::<reqwest::tls::TlsInfo>()
                    .and_then(reqwest::tls::TlsInfo::peer_certificate)
                    .and_then(response::certificate_expiry);
            }
            if !resp.status().is_success() {
                return Err(format!("HTTP {}", resp.status()));
            }
            if let Some(check) = &cfg.assertion {
                let body = transport::read_limited(&mut resp, 1024 * 1024)
                    .await
                    .map_err(message)?;
                check.check(&body)?;
            }
        }
        Kind::Tcp => {
            let (host, port) = monitors::tcp_address(&cfg.target, local).map_err(|e| e.1)?;
            let addresses = transport::addresses(&host, port, local)
                .await
                .map_err(message)?;
            TcpStream::connect(&addresses[..])
                .await
                .map_err(|_| "TCP 连接失败")?;
        }
        Kind::Heartbeat => unreachable!(),
    }
    Ok(())
}

pub async fn check(app: &Shared, id: i64, manual: bool) -> Result<()> {
    let _permit = app
        .probe_slots
        .try_acquire()
        .map_err(|_| Error(StatusCode::TOO_MANY_REQUESTS, "检测繁忙，请稍后再试"))?;
    if let Some(mut m) = app
        .db
        .run(async move |db| monitors::claim(db, id, manual).await)
        .await?
    {
        let started = Instant::now();
        let reason = timeout(
            Duration::from_secs(m.config.timeout as u64),
            probe(&m.config, app.local_monitors, &mut m.state.cert_expires_at),
        )
        .await
        .unwrap_or_else(|_| Err("检测超时".into()))
        .err();
        let ms = started.elapsed().as_millis() as i64;
        let recorded = app
            .db
            .run(async move |db| monitors::complete(db, m, ms, reason).await)
            .await?;
        if manual && !recorded {
            return Err(Error(
                StatusCode::CONFLICT,
                "监控状态或配置已变更，本次检测结果已丢弃",
            ));
        }
    }
    app.runtime.monitor_changed();
    Ok(())
}

async fn notify(app: &Shared) -> Result<bool> {
    let capacity = app.capacity.clone();
    let Some((id, batch)) = app
        .db
        .run(async move |db| monitors::reserve_alert(db, capacity).await)
        .await?
    else {
        return Ok(false);
    };
    if let Some(batch) = batch {
        let _permits = batch.permits;
        let results = futures_util::future::join_all(
            batch.jobs.into_iter().map(|job| runtime::execute(app, job)),
        )
        .await;
        let status = if results
            .iter()
            .all(|r| matches!(r,Ok(m) if m.status=="success"))
        {
            "success"
        } else {
            "failed"
        };
        app.db
            .run(async move |db| {
                db.execute(
                    "UPDATE monitor_alerts SET status=$1 WHERE id=$2",
                    &[&status, &id],
                )
                .await?;
                Ok(())
            })
            .await?;
    } else {
        app.runtime.wake.notify_waiters();
        app.runtime.changed();
    }
    app.runtime.monitor_changed();
    Ok(true)
}

pub fn start(app: &Shared) {
    let weak = Arc::downgrade(app);
    let mut stop = app.runtime.stop.subscribe();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _=stop.changed()=>break,
                _=sleep(Duration::from_secs(1))=>(),
            }
            let Some(app) = weak.upgrade() else { break };
            let slots = app.probe_slots.available_permits();
            let Ok((changed, ids)) = app
                .db
                .run(async move |db| monitors::due(db, slots).await)
                .await
            else {
                eprintln!("Could not update monitor schedules");
                continue;
            };
            if changed {
                app.runtime.monitor_changed();
            }
            for id in ids {
                let app = app.clone();
                let guard = stop.clone();
                tokio::spawn(async move {
                    if !*guard.borrow() && check(&app, id, false).await.is_err() {
                        eprintln!("Could not complete scheduled check for monitor {id}");
                    }
                });
            }
        }
    });
    let weak = Arc::downgrade(app);
    let mut stop = app.runtime.stop.subscribe();
    tokio::spawn(async move {
        while !*stop.borrow() {
            let Some(app) = weak.upgrade() else { break };
            match notify(&app).await {
                Ok(true) => continue,
                Err(_) => eprintln!("Could not process monitor alert"),
                Ok(false) => (),
            }
            drop(app);
            tokio::select! {
                _=stop.changed()=>break,
                _=sleep(Duration::from_secs(1))=>(),
            }
        }
    });
}
