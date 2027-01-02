use super::*;
use crate::{auth, delivery, input::Input};
use serde_json::{Value, json};

mod membership;
mod stats;
pub use stats::{detail, list, overview, prune};
mod alerts;
pub mod notification;
pub mod pages;
mod rules;
pub use alerts::{finish_alert, reserve_alert};
pub use rules::{Window, mute, transitions};

const MISSING_MONITOR: Error = Error(StatusCode::NOT_FOUND, "监控不存在");
const DAY: i64 = 86400;

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Http,
    Tcp,
    Heartbeat,
}

#[derive(Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    // Only present on the admin edit snapshot. Never persisted with config.
    #[serde(skip_serializing)]
    pub revision: Option<String>,
    pub name: String,
    pub public_name: String,
    pub kind: Kind,
    pub target: String,
    pub interval: i64,
    pub timeout: i64,
    pub retry: i64,
    pub failures: i64,
    pub recoveries: i64,
    pub grace: i64,
    pub repeat: i64,
    pub recovery: bool,
    pub channel_id: Option<i64>,
    pub assertion: Option<crate::monitor::ResponseCheck>,
    pub cert_days: i64,
    pub maintenance: Option<Window>,
    pub mute_until: Option<i64>,
    pub alert_title: String,
    pub alert_content: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            revision: None,
            name: String::new(),
            public_name: String::new(),
            kind: Kind::Http,
            target: String::new(),
            interval: 60,
            timeout: 10,
            retry: 20,
            failures: 3,
            recoveries: 2,
            grace: 0,
            repeat: 0,
            recovery: true,
            channel_id: None,
            assertion: None,
            cert_days: 0,
            maintenance: None,
            mute_until: None,
            alert_title: String::new(),
            alert_content: String::new(),
        }
    }
}

pub fn tcp_address(target: &str, local: bool) -> Result<(String, u16)> {
    let (host, port) = target.rsplit_once(':').ok_or(invalid("请填写主机和端口"))?;
    let port = port
        .parse::<u16>()
        .ok()
        .filter(|p| *p > 0)
        .ok_or(invalid("端口应为 1 至 65535"))?;
    if host.is_empty() || host.contains(['/', '?', '#', '@', '\\']) {
        return Err(invalid("请填写主机和端口"));
    }
    let url = delivery::endpoint(&format!("http://{host}:{port}"), local)?;
    Ok((
        url.host_str()
            .unwrap_or_default()
            .trim_matches(['[', ']'])
            .into(),
        port,
    ))
}

impl Config {
    fn validate(&mut self, local: bool) -> Result<()> {
        self.name = self.name.trim().into();
        self.public_name = self.public_name.trim().into();
        if self.public_name.chars().count() > 80 || self.public_name.chars().any(char::is_control) {
            return Err(invalid("公开名称最多 80 个字符"));
        }
        self.target = self.target.trim().into();
        if !(1..=80).contains(&self.name.chars().count()) || self.name.chars().any(char::is_control)
        {
            return Err(invalid("监控名称应为 1 至 80 个字符"));
        }
        if !(10..=31 * DAY).contains(&self.interval)
            || !(1..=60).contains(&self.timeout)
            || !(5..=3600).contains(&self.retry)
            || !(1..=10).contains(&self.failures)
            || !(1..=10).contains(&self.recoveries)
            || !(0..=7 * DAY).contains(&self.grace)
            || (self.repeat != 0 && !(60..=31 * DAY).contains(&self.repeat))
        {
            return Err(invalid("检测间隔、超时、重试次数或提醒周期超出范围"));
        }
        self.validate_rules()?;
        match self.kind {
            Kind::Http => {
                let url = delivery::endpoint(&self.target, local)?;
                if self.cert_days > 0 && url.scheme() != "https" {
                    return Err(invalid("证书提醒需要 HTTPS 地址"));
                }
            }
            Kind::Tcp => {
                tcp_address(&self.target, local)?;
            }
            Kind::Heartbeat => self.target.clear(),
        }
        Ok(())
    }

    fn initial_due(&self, at: i64) -> i64 {
        if self.kind == Kind::Heartbeat {
            at + self.interval + self.grace
        } else {
            at
        }
    }

    fn next_due(&self, state: &State, at: i64) -> i64 {
        if state.streak > 0 {
            at + self.retry
        } else if state.status == Status::Down {
            let next = at + self.interval;
            if self.repeat > 0 && !state.deferred {
                next.min(state.last_alert.unwrap_or(at) + self.repeat)
            } else {
                next
            }
        } else if self.kind == Kind::Heartbeat {
            self.initial_due(at)
        } else {
            at + self.interval
        }
    }
}

#[derive(Serialize, Deserialize, Copy, Clone, PartialEq, Eq, Default, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Unknown,
    Up,
    Down,
    Paused,
    Maintenance,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub status: Status,
    pub since: i64,
    pub last_at: Option<i64>,
    pub last_beat: Option<i64>,
    pub ms: Option<i64>,
    pub reason: Option<String>,
    streak: i64,
    last_alert: Option<i64>,
    pub cert_expires_at: Option<i64>,
    cert_notified: Option<i64>,
    // Sites behind a load balancer can also serve other unexpired certificates.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    prior_cert_expiries: Vec<i64>,
    deferred: bool,
}

#[derive(Serialize)]
pub struct Monitor {
    pub id: i64,
    pub config: Config,
    pub state: State,
    pub next_at: Option<i64>,
    #[serde(skip)]
    revision: i64,
    #[serde(skip)]
    busy_until: i64,
}

fn encode(data: &impl Serialize) -> Result<String> {
    serde_json::to_string(data).map_err(|_| internal("无法保存监控"))
}

fn read_monitor(row: &Row) -> Result<Monitor> {
    Ok(Monitor {
        id: row.try_get("id")?,
        config: serde_json::from_str(row.try_get("config")?)
            .map_err(|_| internal("无法读取监控配置"))?,
        state: serde_json::from_str(row.try_get("state")?)
            .map_err(|_| internal("无法读取监控状态"))?,
        next_at: row.try_get("next_at")?,
        revision: row.try_get("revision")?,
        busy_until: row.try_get("busy_until")?,
    })
}

pub async fn get(db: &Transaction<'_>, id: i64) -> Result<Monitor> {
    let row = db
        .query_opt(
            "SELECT id,config,state,next_at,revision,busy_until FROM monitors WHERE id=$1",
            &[&id],
        )
        .await?
        .ok_or(MISSING_MONITOR)?;
    read_monitor(&row)
}

pub async fn save(
    db: &Transaction<'_>,
    id: Option<i64>,
    mut config: Config,
    local: bool,
) -> Result<Value> {
    let revision = config.revision.take();
    if id.is_some() != revision.is_some() {
        return Err(invalid("请使用正确的监控配置版本"));
    }
    config.validate(local)?;
    let alias = std::mem::take(&mut config.public_name);
    let current = match id {
        Some(id) => Some(get(db, id).await?),
        None => None,
    };
    if let Some(m) = &current
        && Some(membership::edit_revision(db, m).await?) != revision
    {
        return Err(Error(
            StatusCode::CONFLICT,
            "监控配置或默认页公开名称已更改，请重新打开编辑窗口",
        ));
    }
    let persist = settings::read_settings(db).await?.persist;
    let plan = Input {
        content: "测试通知".into(),
        ..Default::default()
    }
    .normalize(false)?;
    dispatch::resolve(db, config.channel_id, &plan, persist).await?;
    let at = now();
    let mut key = None;
    let mut monitor = if let Some(mut m) = current {
        if m.config.kind != config.kind {
            return Err(invalid("请新建监控来更换检测类型"));
        }
        let target_changed = m.config.target != config.target;
        let changed = target_changed || m.config.assertion != config.assertion;
        let was_paused = m.state.status == Status::Paused;
        let mut state = m.state;
        let mut next = m.next_at;
        // Reset a changed confirmation threshold before choosing the next
        // retry or reminder. The opposite threshold cannot affect this streak.
        let threshold_changed = if state.status == Status::Down {
            config.recoveries != m.config.recoveries
        } else {
            config.failures != m.config.failures
        };
        let reset_streak = state.streak > 0 && threshold_changed;
        if reset_streak {
            state.streak = 0;
        }
        if changed {
            close(db, m.id, at, "edited").await?;
            state = State {
                since: at,
                status: if was_paused {
                    Status::Paused
                } else {
                    Status::Unknown
                },
                cert_notified: state.cert_notified,
                prior_cert_expiries: state.prior_cert_expiries,
                cert_expires_at: state.cert_expires_at,
                ..Default::default()
            };
            next = (!was_paused).then(|| config.initial_due(at));
        } else if next.is_some() && state.status != Status::Down && config.kind == Kind::Heartbeat {
            next =
                Some(config.initial_due(state.last_beat.unwrap_or(state.since).max(state.since)));
        } else if next.is_some() && config.interval != m.config.interval {
            next = Some(at);
        } else if next.is_some()
            && (reset_streak
                || (state.streak > 0 && config.retry != m.config.retry)
                || (state.status == Status::Down && config.repeat != m.config.repeat))
        {
            next = Some(config.next_due(&state, state.last_at.unwrap_or(at)));
        }
        if target_changed || config.cert_days == 0 {
            state.cert_notified = None;
            state.prior_cert_expiries.clear();
            state.cert_expires_at = None;
        }
        m.config = config;
        m.state = state;
        m.next_at = next;
        m
    } else {
        if config.kind == Kind::Heartbeat {
            key = Some(auth::random_key()?);
        }
        let state = State {
            since: at,
            ..Default::default()
        };
        let row = db.query_one(
            "INSERT INTO monitors(config,channel_id,key_hash,state,next_at) VALUES($1,$2,$3,$4,$5)
             RETURNING id,config,state,next_at,revision,busy_until",
            &[&encode(&config)?, &config.channel_id, &key.as_deref().map(auth::digest), &encode(&state)?, &config.initial_due(at)],
        ).await?;
        read_monitor(&row)?
    };
    monitor.sync_rules(db, at, true).await?;
    membership::set_default(db, monitor.id, &alias).await?;
    Ok(json!({"id":monitor.id,"key":key}))
}

pub async fn rotate(db: &Transaction<'_>, id: i64) -> Result<Value> {
    let key = auth::random_key()?;
    if db
        .execute(
            "UPDATE monitors SET key_hash=$1 WHERE id=$2 AND key_hash IS NOT NULL",
            &[&auth::digest(&key), &id],
        )
        .await?
        == 0
    {
        return Err(MISSING_MONITOR);
    }
    Ok(json!({"key":key}))
}

pub async fn remove(db: &Transaction<'_>, id: i64) -> Result<()> {
    if db
        .execute("DELETE FROM monitors WHERE id=$1", &[&id])
        .await?
        == 0
    {
        return Err(MISSING_MONITOR);
    }
    Ok(())
}

async fn close(db: &Transaction<'_>, id: i64, at: i64, resolution: &str) -> Result<()> {
    db.execute(
        "UPDATE monitor_incidents SET ended=$1,resolution=$2 WHERE monitor_id=$3 AND ended IS NULL",
        &[&at, &resolution, &id],
    )
    .await?;
    Ok(())
}

pub async fn pause(db: &Transaction<'_>, id: i64, paused: bool) -> Result<()> {
    let mut m = get(db, id).await?;
    if paused == (m.state.status == Status::Paused) {
        return Ok(());
    }
    let at = now();
    close(db, id, at, "paused").await?;
    m.state = State {
        since: at,
        last_at: m.state.last_at,
        last_beat: m.state.last_beat,
        cert_expires_at: m.state.cert_expires_at,
        cert_notified: m.state.cert_notified,
        prior_cert_expiries: m.state.prior_cert_expiries,
        ms: m.state.ms,
        status: if paused {
            Status::Paused
        } else {
            Status::Unknown
        },
        ..Default::default()
    };
    m.next_at = (!paused).then(|| m.config.initial_due(at));
    m.sync_rules(db, at, true).await?;
    Ok(())
}

impl Monitor {
    async fn write(&self, db: &Transaction<'_>) -> Result<()> {
        db.execute(
            "UPDATE monitors SET state=$1,next_at=$2,busy_until=0,revision=revision+1 WHERE id=$3",
            &[&encode(&self.state)?, &self.next_at, &self.id],
        )
        .await?;
        Ok(())
    }

    async fn record(
        &mut self,
        db: &Transaction<'_>,
        at: i64,
        ms: Option<i64>,
        reason: Option<String>,
    ) -> Result<()> {
        let cfg = &self.config;
        let s = &mut self.state;
        let ok = reason.is_none();
        let beat = cfg.kind == Kind::Heartbeat;
        s.last_at = Some(at);
        s.ms = ms;
        s.reason = reason;
        if beat && ok {
            s.last_beat = Some(at);
        }
        let down = s.status == Status::Down;
        let mut alert = None;
        let mut started = s.since;
        // Only an observation that contradicts the confirmed state advances a streak.
        let observed_down = !ok;
        if observed_down != down {
            s.streak += 1;
            let threshold = if down { cfg.recoveries } else { cfg.failures };
            if beat || s.streak >= threshold {
                s.streak = 0;
                s.since = at;
                if down {
                    s.status = Status::Up;
                    close(db, self.id, at, "recovered").await?;
                    if cfg.recovery && !s.deferred {
                        alert = Some("recovery");
                    }
                    s.deferred = false;
                } else {
                    started = at;
                    s.status = Status::Down;
                    db.execute(
                        "INSERT INTO monitor_incidents(monitor_id,started,reason) VALUES($1,$2,$3)",
                        &[&self.id, &at, &s.reason],
                    )
                    .await?;
                    alert = Some("down");
                }
            }
        } else {
            s.streak = 0;
            if ok && s.status == Status::Unknown {
                s.status = Status::Up;
                s.since = at;
            }
            if down && s.deferred && !cfg.muted(at) {
                alert = Some("down");
            } else if down
                && !s.deferred
                && cfg.repeat > 0
                && s.last_alert.is_some_and(|a| at - a >= cfg.repeat)
            {
                alert = Some("reminder");
            }
        }
        if let Some(kind) = alert {
            if kind == "down" {
                s.deferred = cfg.muted(at);
            }
            notification::enqueue(db, self.id, cfg, s, kind, at, started).await?;
            s.last_alert = Some(at);
        }
        s.prior_cert_expiries.retain(|expiry| *expiry > at);
        if let Some(expiry) = s.cert_expires_at
            && cfg.cert_days > 0
            && expiry > at
            && expiry - at <= cfg.cert_days * DAY
            && s.cert_notified != Some(expiry)
            && !s.prior_cert_expiries.contains(&expiry)
            && !cfg.muted(at)
        {
            notification::enqueue(db, self.id, cfg, s, "certificate", at, at).await?;
            if let Some(previous) = s.cert_notified.replace(expiry)
                && previous > at
            {
                s.prior_cert_expiries.push(previous);
            }
        }
        self.next_at = Some(cfg.next_due(s, at));
        stats::sample(db, self.id, at, ok, ms, s.reason.as_deref()).await?;
        self.write(db).await
    }
}

pub async fn heartbeat(db: &Transaction<'_>, key: String) -> Result<()> {
    let row = db
        .query_opt(
            "SELECT id,config,state,next_at,revision,busy_until FROM monitors WHERE key_hash=$1",
            &[&auth::digest(&key)],
        )
        .await?
        .ok_or(MISSING_MONITOR)?;
    let mut m = read_monitor(&row)?;
    let at = now();
    if m.state.status == Status::Paused {
        return Err(MISSING_MONITOR);
    }
    if m.config.maintaining(at) {
        return Ok(());
    }
    if m.state.status == Status::Maintenance {
        m.sync_rules(db, at, false).await?;
    }
    if m.next_at.is_some_and(|due| due < at) && m.state.status != Status::Down {
        m.record(db, at, None, Some("心跳超时".into())).await?;
    }
    m.record(db, at, None, None).await?;
    Ok(())
}

// Heartbeats only require a database observation. Never wait for an HTTP/TCP
// permit to expire them, including when every network slot is occupied.
pub async fn due(db: &Transaction<'_>, slots: usize) -> Result<(bool, Vec<i64>)> {
    let mut changed = transitions(db).await?;
    let at = now();
    // A heartbeat at exactly the deadline is still on time.
    let overdue = db
        .query(
            "SELECT id,config,state,next_at,revision,busy_until FROM monitors
         WHERE key_hash IS NOT NULL AND next_at<$1",
            &[&at],
        )
        .await?;
    for row in overdue {
        let mut m = read_monitor(&row)?;
        if !m.config.maintaining(at) {
            m.record(db, at, None, Some("心跳超时".into())).await?;
            changed = true;
        }
    }
    if slots == 0 {
        return Ok((changed, Vec::new()));
    }
    let ids = db
        .query(
            "SELECT id FROM monitors WHERE key_hash IS NULL AND next_at<=$1
         AND busy_until<=$1 ORDER BY next_at,id LIMIT $2",
            &[&at, &(slots as i64)],
        )
        .await?
        .iter()
        .map(|r| r.try_get(0))
        .collect::<std::result::Result<_, _>>()?;
    Ok((changed, ids))
}

// Use a bounded lease so a cancelled request cannot strand a monitor.
// A stale probe may never overwrite a newer lease, edit, pause or heartbeat.
pub async fn claim(db: &Transaction<'_>, id: i64, manual: bool) -> Result<Option<Monitor>> {
    let mut m = get(db, id).await?;
    let at = now();
    if m.config.maintaining(at) {
        if manual {
            return Err(Error(StatusCode::CONFLICT, "维护期间暂停检测"));
        }
        return Ok(None);
    }
    if m.next_at.is_none()
        || m.busy_until > at
        || (!manual && m.next_at.is_some_and(|due| due > at))
    {
        if manual {
            return Err(Error(StatusCode::CONFLICT, "监控已暂停或正在检测"));
        }
        return Ok(None);
    }
    if m.config.kind == Kind::Heartbeat {
        return Err(invalid("心跳监控需要由任务主动上报"));
    }
    m.revision += 1;
    db.execute(
        "UPDATE monitors SET busy_until=$1,revision=$2 WHERE id=$3",
        &[&(at + m.config.timeout + 5), &m.revision, &id],
    )
    .await?;
    Ok(Some(m))
}

pub async fn complete(
    db: &Transaction<'_>,
    mut m: Monitor,
    ms: i64,
    reason: Option<String>,
) -> Result<bool> {
    let current = db
        .query_opt(
            "SELECT config FROM monitors WHERE id=$1 AND revision=$2",
            &[&m.id, &m.revision],
        )
        .await?;
    let at = now();
    if let Some(row) = current
        && !m.config.maintaining(at)
    {
        // Reload only the property which can change without a new revision.
        #[derive(Deserialize)]
        struct Silence {
            mute_until: Option<i64>,
        }
        m.config.mute_until = serde_json::from_str::<Silence>(row.try_get("config")?)
            .map_err(|_| internal("无法读取告警静默时间"))?
            .mute_until;
        m.record(db, at, Some(ms), reason).await?;
        return Ok(true);
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn heartbeat_deadlines_are_processed_with_no_network_slots() {
        let db = Db::test().await;
        db.run(async |db| {
            save(
                db,
                None,
                Config {
                    name: "busy".into(),
                    target: "https://example.com".into(),
                    ..Default::default()
                },
                false,
            )
            .await?;
            for name in ["nightly", "hourly"] {
                save(
                    db,
                    None,
                    Config {
                        name: name.into(),
                        kind: Kind::Heartbeat,
                        ..Default::default()
                    },
                    false,
                )
                .await?;
            }
            db.execute("UPDATE monitors SET next_at=$1", &[&(now() - 1)])
                .await?;
            assert_eq!(due(db, 0).await?, (true, vec![]));
            for id in [2, 3] {
                let info = detail(db, id).await?;
                assert_eq!(info["state"]["status"], "down");
                assert_eq!(info["incidents"][0]["reason"], "心跳超时");
                assert_eq!(info["alerts"][0]["kind"], "down");
            }
            assert_eq!(detail(db, 1).await?["checks"], json!([]));
            assert_eq!(due(db, 1).await?, (false, vec![1]));
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn changing_recovery_threshold_and_repeat_uses_the_new_reminder_deadline() {
        let db = Db::test().await;
        db.run(async |db| {
            save(
                db,
                None,
                Config {
                    name: "web".into(),
                    target: "https://example.com".into(),
                    failures: 1,
                    recoveries: 2,
                    retry: 3600,
                    interval: DAY,
                    ..Default::default()
                },
                false,
            )
            .await?;
            let at = now() - 30;
            let mut m = get(db, 1).await?;
            m.record(db, at, Some(10), Some("HTTP 503".into())).await?;
            m.record(db, at + 10, Some(10), None).await?;
            assert_eq!(m.state.streak, 1);
            assert_eq!(m.next_at, Some(at + 3610));
            m.config.revision = Some(membership::edit_revision(db, &m).await?);
            m.config.recoveries = 1;
            m.config.repeat = 60;
            save(db, Some(1), m.config, false).await?;
            let m = get(db, 1).await?;
            assert_eq!(m.state.streak, 0);
            assert_eq!(m.next_at, Some(at + 60));
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn editing_repeat_or_retry_reschedules_from_existing_observations() {
        let db = Db::test().await;
        db.run(async |db| {
            let at = now() - 120;
            save(
                db,
                None,
                Config {
                    name: "nightly".into(),
                    kind: Kind::Heartbeat,
                    interval: DAY,
                    ..Default::default()
                },
                false,
            )
            .await?;
            let mut m = get(db, 1).await?;
            m.record(db, at, None, Some("心跳超时".into())).await?;
            assert_eq!(m.next_at, Some(at + DAY));
            m.config.revision = Some(membership::edit_revision(db, &m).await?);
            m.config.repeat = 60;
            save(db, Some(1), m.config, false).await?;
            assert_eq!(get(db, 1).await?.next_at, Some(at + 60));
            assert!(due(db, 0).await?.0);
            assert_eq!(detail(db, 1).await?["alerts"][0]["kind"], "reminder");
            let mut m = get(db, 1).await?;
            m.config.revision = Some(membership::edit_revision(db, &m).await?);
            m.config.repeat = 0;
            save(db, Some(1), m.config, false).await?;
            assert_eq!(
                get(db, 1).await?.next_at,
                Some(m.state.last_at.unwrap() + DAY)
            );

            save(
                db,
                None,
                Config {
                    name: "web".into(),
                    target: "https://example.com".into(),
                    retry: 3600,
                    ..Default::default()
                },
                false,
            )
            .await?;
            let mut m = get(db, 2).await?;
            m.record(db, at, Some(2), Some("HTTP 500".into())).await?;
            assert_eq!(m.next_at, Some(at + 3600));
            m.config.revision = Some(membership::edit_revision(db, &m).await?);
            m.config.retry = 5;
            save(db, Some(2), m.config, false).await?;
            assert_eq!(get(db, 2).await?.next_at, Some(at + 5));
            assert_eq!(due(db, 1).await?.1, vec![2]);
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn thresholds_survive_restart_and_stale_results_are_discarded() {
        let db = Db::test().await;
        db.run(async |db| {
            let cfg = Config {
                name: "web".into(),
                target: "https://example.com".into(),
                ..Default::default()
            };
            save(db, None, cfg, false).await?;
            for ok in [false, true, false, false] {
                let m = claim(db, 1, true).await?.unwrap();
                complete(db, m, 12, (!ok).then(|| "HTTP 500".into())).await?;
            }
            assert_eq!(get(db, 1).await?.state.status, Status::Up);
            assert_eq!(detail(db, 1).await?["alerts"], json!([]));
            Ok(())
        })
        .await
        .unwrap();
        let db = db.reopen().await;
        db.run(async |db| {
            for ok in [false, false, true, false, true, true, true] {
                let m = claim(db, 1, true).await?.unwrap();
                complete(db, m, 23, (!ok).then(|| "HTTP 500".into())).await?;
            }
            let info = detail(db, 1).await?;
            assert_eq!(info["state"]["status"], "up");
            assert_eq!(info["alerts"].as_array().unwrap().len(), 2);
            assert_eq!(info["alerts"][0]["kind"], "recovery");
            assert_eq!(info["incidents"][0]["resolution"], "recovered");
            assert_eq!(info["day"], json!([5, 11]));
            let m = claim(db, 1, true).await?.unwrap();
            assert!(claim(db, 1, true).await.is_err());
            pause(db, 1, true).await?;
            assert!(!complete(db, m, 19, None).await?);
            let paused = get(db, 1).await?.state;
            assert_eq!(paused.status, Status::Paused);
            assert_eq!(paused.ms, Some(23));
            assert!(paused.last_at.is_some());
            assert_eq!(detail(db, 1).await?["day"], json!([5, 11]));
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn retention_keeps_daily_rollups_and_incidents_after_raw_checks_expire() {
        let db = Db::test().await;
        db.run(async |db| {
            save(
                db,
                None,
                Config {
                    name: "backup".into(),
                    kind: Kind::Heartbeat,
                    recovery: false,
                    repeat: 60,
                    ..Default::default()
                },
                false,
            )
            .await?;
            let mut m = get(db, 1).await?;
            let at = now() - 8 * DAY;
            for delta in [0, 59, 60] {
                m.record(db, at + delta, None, Some("心跳超时".into()))
                    .await?;
            }
            m.record(db, at + 90, None, None).await?;
            for age in [100, 370] {
                stats::sample(db, 1, now() - age * DAY, true, None, None).await?;
            }
            prune(db).await?;
            let info = detail(db, 1).await?;
            assert_eq!(info["checks"], json!([]));
            assert_eq!(info["week"], json!([0, 0]));
            assert_eq!(info["month"], json!([1, 4]));
            assert_eq!(info["incidents"][0]["resolution"], "recovered");
            assert_eq!(info["alerts"].as_array().unwrap().len(), 2);
            assert_eq!(info["alerts"][0]["kind"], "reminder");
            let total: i64 = db
                .query_one(
                    "SELECT sum(total)::bigint FROM monitor_stats WHERE period=86400",
                    &[],
                )
                .await?
                .try_get(0)?;
            assert_eq!(total, 5);
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn unclaimed_alerts_survive_restart_and_reservation_is_atomic() {
        let db = Db::test().await;
        db.run(async |db| {
            save(
                db,
                None,
                Config {
                    name: "service".into(),
                    target: "https://example.com".into(),
                    failures: 1,
                    ..Default::default()
                },
                false,
            )
            .await?;
            let m = claim(db, 1, true).await?.unwrap();
            complete(db, m, 52, Some("HTTP 503".into())).await?;
            // A new constraint forces the queue insertion to fail in its own
            // transaction, without disrupting already-recorded alerts.
            db.batch_execute("ALTER TABLE messages ADD CONSTRAINT reject_alert CHECK (false)")
                .await?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(
            db.run(async |db| reserve_alert(
                db,
                std::sync::Arc::new(tokio::sync::Semaphore::new(1))
            )
            .await)
                .await
                .is_err()
        );
        db.run(async |db| {
            db.batch_execute("ALTER TABLE messages DROP CONSTRAINT reject_alert")
                .await?;
            assert_eq!(detail(db, 1).await?["alerts"][0]["status"], "pending");
            Ok(())
        })
        .await
        .unwrap();
        let db = db.reopen().await;
        db.run(async |db| {
            let capacity = std::sync::Arc::new(tokio::sync::Semaphore::new(1));
            assert!(reserve_alert(db, capacity.clone()).await?.is_some());
            assert!(reserve_alert(db, capacity).await?.is_none());
            Ok(())
        })
        .await
        .unwrap();
        let db = db.reopen().await;
        let job = db.claim().await.unwrap().unwrap();
        assert_eq!(job.message.title, "service 发生故障");
        assert!(db.claim().await.unwrap().is_none());
    }
}
