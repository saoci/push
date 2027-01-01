use super::*;
use crate::{
    auth::{self, Action, DENIED, Grant, Scope},
    delivery,
    input::{Body, Plan},
};
use std::{collections::HashSet, sync::Arc};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

pub struct Job {
    pub channel: Channel,
    pub message: Message,
}
pub struct Batch {
    pub jobs: Vec<Job>,
    pub uuid: String,
    pub permits: Option<OwnedSemaphorePermit>,
    pub grant: Grant,
    // A replay never owns jobs. An empty result means history was erased.
    pub replay: Option<Vec<Message>>,
}

pub(super) fn resolve(
    db: &sql::Connection,
    channel_id: Option<i64>,
    plan: &Plan,
    persist: bool,
) -> Result<Vec<(Channel, String, i64)>> {
    let requested = if let Some(id) = channel_id {
        let ch = by_id(db, id)?;
        if !plan.names.is_empty() && (plan.names.len() != 1 || plan.names[0] != ch.name) {
            return Err(DENIED);
        }
        vec![ch]
    } else if plan.names.is_empty() {
        let default = db.query_row("SELECT id FROM channels WHERE is_default=1", [], |r| {
            r.get(0)
        })?;
        vec![by_id(db, default)?]
    } else {
        plan.names
            .iter()
            .map(|n| by_name(db, n))
            .collect::<Result<Vec<_>>>()?
    };
    let mut jobs = Vec::new();
    let mut seen = delivery::Recipients::default();
    let mut add = |ch: Channel, to: String, owner: i64| -> Result<()> {
        if !ch.enabled {
            return Err(invalid("所选通道或群组成员已停用"));
        }
        if !seen.insert(&ch, &to)? {
            return Ok(());
        }
        if jobs.len() >= 16 {
            return Err(invalid("展开群组后最多发送到 16 个目标"));
        }
        jobs.push((ch, to, owner));
        Ok(())
    };
    for ch in requested {
        if !ch.enabled {
            return Err(invalid("所选通道已停用"));
        }
        let id = ch.id;
        if ch.kind == "group" {
            let targets = plan.body.to.split('|').collect::<Vec<_>>();
            if !plan.body.to.is_empty() && targets.len() != ch.members.len() {
                return Err(invalid("群组接收人需与成员顺序和数量对应，使用 | 分隔"));
            }
            for (i, m) in ch.members.into_iter().enumerate() {
                let to = if plan.body.to.is_empty() {
                    m.to
                } else {
                    targets[i].to_string()
                };
                add(by_id(db, m.id)?, to, id)?;
            }
        } else {
            add(ch, plan.body.to.clone(), id)?;
        }
    }
    if jobs.is_empty() {
        return Err(invalid("请先配置通道"));
    }
    if !persist && (plan.queued || jobs.iter().any(|(ch, _, _)| ch.kind == "inbox")) {
        return Err(invalid("异步推送和本地收件箱需要开启消息记录"));
    }
    Ok(jobs)
}

fn check_queue(tx: &sql::Transaction, count: usize) -> Result<()> {
    let waiting: i64 = tx.query_row("SELECT count(*) FROM messages WHERE queued=1", [], |r| {
        r.get(0)
    })?;
    if waiting + count as i64 > 1024 {
        return Err(Error(StatusCode::TOO_MANY_REQUESTS, "队列已满，请稍后重试"));
    }
    Ok(())
}

fn admission(
    tx: &sql::Transaction,
    queued: bool,
    count: usize,
    capacity: Arc<Semaphore>,
) -> Result<Option<OwnedSemaphorePermit>> {
    if queued {
        check_queue(tx, count)?;
        Ok(None)
    } else {
        let permits = capacity
            .try_acquire_many_owned(count as u32)
            .map_err(|_| Error(StatusCode::TOO_MANY_REQUESTS, "当前推送较多，请稍后重试"))?;
        Ok(Some(permits))
    }
}

fn insert_message(
    tx: &sql::Transaction,
    msg: &Message,
    owner: i64,
    link: Option<&str>,
    scope: &Scope,
) -> Result<i64> {
    tx.execute(
        "INSERT INTO messages(
            channel_id,channel,kind,title,content,description,render_mode,url,
            recipient,batch,owner_id,link,queued,created_at,retry_guard,issuer_hash,route_guard,share_expires_at
         ) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        params![
            msg.channel_id,
            msg.channel,
            msg.kind,
            msg.title,
            msg.content,
            msg.description,
            msg.render_mode,
            msg.url,
            msg.to,
            msg.uuid,
            owner,
            link,
            msg.status == "queued",
            msg.created_at,
            retry_guard(tx, scope, &msg.uuid, msg.channel_id, owner)?,
            scope.issuer(),
            retry_guard(tx, &Scope::All, &msg.uuid, msg.channel_id, owner)?,
            msg.share_expires_at,
        ],
    )?;
    Ok(tx.last_insert_rowid())
}

// Bind retries to the issuing token and both route versions. Changing a
// group, credentials or the default recipient must never retarget old data.
fn retry_guard(
    db: &sql::Connection,
    scope: &Scope,
    batch: &str,
    channel: i64,
    owner: i64,
) -> Result<Option<String>> {
    let key: &str = match scope {
        Scope::All => "admin",
        Scope::Global(hash) | Scope::Channel(hash) | Scope::Named(hash) => hash,
        _ => return Ok(None),
    };
    let revisions = db
        .query_row(
            "SELECT c.revision,o.revision FROM channels c, channels o WHERE c.id=? AND o.id=?",
            [channel, owner],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
        )
        .optional()?
        .ok_or(Error(StatusCode::CONFLICT, "原通道已删除，无法重试"))?;
    Ok(Some(crate::auth::digest(&format!(
        "{key}:{batch}:{channel}:{owner}:{}:{}",
        revisions.0, revisions.1
    ))))
}

// The console and token APIs use independent proofs for the same route.
// Check both the destination channel and its group before enqueueing.
fn checked_target(
    db: &sql::Connection,
    scope: &Scope,
    m: &Message,
    owner: i64,
    guard: Option<&str>,
) -> Result<Channel> {
    if guard.is_none() || guard != retry_guard(db, scope, &m.uuid, m.channel_id, owner)?.as_deref()
    {
        let reason = if matches!(scope, Scope::All) {
            "原通道或群组已变更，或旧记录缺少配置版本，无法安全重试"
        } else {
            "请使用原推送令牌重试，通道或群组变更后不支持重试"
        };
        return Err(Error(StatusCode::CONFLICT, reason));
    }
    let ch = by_id(db, m.channel_id)?;
    if !ch.enabled || (owner != ch.id && !by_id(db, owner)?.enabled) {
        return Err(Error(StatusCode::CONFLICT, "原通道已停用"));
    }
    Ok(ch)
}

fn create_batch(
    tx: &sql::Transaction,
    scope: &Scope,
    grant: Grant,
    cfg: &Settings,
    targets: Vec<(Channel, Body, i64)>,
    queued: bool,
    permits: Option<OwnedSemaphorePermit>,
) -> Result<Batch> {
    let uuid = uuid::Uuid::new_v4().to_string();
    let created_at = tx.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
    let mut jobs = Vec::with_capacity(targets.len());
    for (channel, body, owner) in targets {
        let link = (cfg.share && cfg.persist)
            .then(crate::auth::random_key)
            .transpose()?;
        let mut message = Message {
            id: 0,
            channel_id: channel.id,
            channel: channel.name.clone(),
            kind: channel.kind.clone(),
            body,
            uuid: uuid.clone(),
            share_url: link
                .as_ref()
                .map(|key| format!("{}/message/{key}", cfg.base_url)),
            created_at,
            status: if queued { "queued" } else { "pending" }.into(),
            share_expires_at: (link.is_some() && cfg.share_hours > 0)
                .then(|| created_at + i64::from(cfg.share_hours) * 3600),
            ..Default::default()
        };
        if cfg.persist {
            message.id = insert_message(tx, &message, owner, link.as_deref(), scope)?;
        }
        jobs.push(Job { channel, message });
    }
    Ok(Batch {
        jobs,
        uuid,
        permits,
        grant,
        replay: None,
    })
}

#[derive(Serialize)]
pub struct BatchStatus {
    pub uuid: String,
    pub retryable_ids: Vec<i64>,
    pub items: Vec<Message>,
    pub removed: i64,
    pub removed_failed: i64,
}

struct Idempotency {
    key_hash: String,
    fingerprint: String,
}

impl Idempotency {
    fn from_plan(scope: &Scope, plan: &Plan) -> Result<Option<Self>> {
        let Some(key) = &plan.idempotency else {
            return Ok(None);
        };
        let revision = match scope {
            Scope::Hook { revision, .. } => *revision,
            _ => 0,
        };
        let normalized = serde_json::to_string(&(plan, revision))
            .map_err(|_| internal("无法检查请求是否重复"))?;
        Ok(Some(Self {
            key_hash: auth::digest(&format!("{}:{key}", scope.namespace())),
            fingerprint: auth::digest(&normalized),
        }))
    }

    fn lookup(&self, db: &sql::Connection) -> Result<Option<(String, Vec<Message>)>> {
        // Do not expire the reservation while any delivery is still in flight.
        db.execute(
            "DELETE FROM idempotency WHERE key_hash=? AND expires_at<=unixepoch()
             AND NOT EXISTS(SELECT 1 FROM messages WHERE batch=idempotency.batch AND status='pending')",
            [&self.key_hash],
        )?;
        let old: Option<(String, String)> = db
            .query_row(
                "SELECT batch,fingerprint FROM idempotency WHERE key_hash=?",
                [&self.key_hash],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((uuid, fingerprint)) = old else {
            return Ok(None);
        };
        if fingerprint != self.fingerprint {
            return Err(Error(StatusCode::CONFLICT, "该幂等键已用于不同请求"));
        }
        let mut items = db
            .prepare(
                "SELECT * FROM messages WHERE batch=?1 AND NOT EXISTS(
                 SELECT 1 FROM removed_results WHERE batch=?1
             ) ORDER BY id",
            )?
            .query_map([&uuid], message)?
            .collect::<sql::Result<Vec<_>>>()?;
        for m in &mut items {
            // Never return raw link keys or expose new, admin-regenerated links.
            m.share_url = None;
            m.share_expires_at = None;
        }
        Ok(Some((uuid, items)))
    }

    fn save(self, db: &sql::Connection, uuid: &str, hours: u32) -> Result<()> {
        db.execute(
            "INSERT INTO idempotency(key_hash,fingerprint,batch,expires_at)
             VALUES(?,?,?,unixepoch()+?*3600)",
            params![self.key_hash, self.fingerprint, uuid, hours],
        )?;
        Ok(())
    }
}

impl Db {
    pub async fn reserve(
        &self,
        scope: Scope,
        plan: Plan,
        capacity: Arc<Semaphore>,
    ) -> Result<Batch> {
        let limits = self.limits.clone();
        let idempotency = Idempotency::from_plan(&scope, &plan)?;
        self.run(move |db| {
            let tx = db.transaction()?;
            let cfg = settings::read_settings(&tx)?;
            let grant = scope.grant(&tx, Action::Send, &limits, cfg.rpm)?;
            if grant.private && !plan.body.to.is_empty() {
                return Err(Error(StatusCode::FORBIDDEN, "通道令牌仅能向预设接收人发送"));
            }
            if let Some(key) = &idempotency {
                if let Some((uuid, items)) = key.lookup(&tx)? {
                    tx.commit()?;
                    return Ok(Batch {
                        jobs: Vec::new(),
                        uuid,
                        permits: None,
                        grant,
                        replay: Some(items),
                    });
                }
                if !cfg.persist {
                    return Err(invalid("使用 Idempotency-Key 需要开启消息记录"));
                }
            }
            let targets = resolve(&tx, grant.channel_id, &plan, cfg.persist)?;
            let permits = admission(&tx, plan.queued, targets.len(), capacity)?;
            let targets = targets
                .into_iter()
                .map(|(ch, to, owner)| {
                    (
                        ch,
                        Body {
                            to,
                            ..plan.body.clone()
                        },
                        owner,
                    )
                })
                .collect();
            let batch = create_batch(&tx, &scope, grant, &cfg, targets, plan.queued, permits)?;
            if let Some(key) = idempotency {
                key.save(&tx, &batch.uuid, cfg.idempotency_hours)?;
            }
            tx.commit()?;
            Ok(batch)
        })
        .await
    }

    // Claim one row before any network I/O. A crash after this point leaves an
    // uncertain delivery, which startup records as failed instead of duplicating it.
    pub async fn claim(&self) -> Result<Option<Job>> {
        self.run(|db| {
            let tx = db.transaction()?;
            let row = tx
                .query_row(
                    "SELECT * FROM messages WHERE queued=1 ORDER BY id LIMIT 1",
                    [],
                    message,
                )
                .optional()?;
            let Some(mut m) = row else { return Ok(None) };
            let channel = by_id(&tx, m.channel_id)?;
            tx.execute("UPDATE messages SET queued=0 WHERE id=?", [m.id])?;
            attach_share(&mut m, &settings::read_settings(&tx)?);
            m.status = "pending".into();
            tx.commit()?;
            Ok(Some(Job {
                channel,
                message: m,
            }))
        })
        .await
    }

    pub async fn finish(&self, mut m: Message, err: Option<delivery::Failure>) -> Result<Message> {
        m.status = if err.is_some() { "failed" } else { "success" }.into();
        if let Some(err) = err {
            let (kind, reason) = match err {
                delivery::Failure::Rejected(msg) => ("rejected", msg),
                delivery::Failure::Unknown(msg) => ("unknown", msg),
                delivery::Failure::Partial(msg) => ("partial", msg),
            };
            m.failure_kind = Some(kind.into());
            m.error = Some(reason);
        }
        m.completed_at = Some(now());
        m.diagnose();
        if m.id == 0 {
            return Ok(m);
        }
        self.run(move |db| {
            if db.execute(
                "UPDATE messages SET status=?,error=?,failure_kind=?,duration_ms=?,completed_at=?
                    WHERE id=? AND status='pending' AND queued=0",
                params![
                    m.status,
                    m.error,
                    m.failure_kind,
                    m.duration_ms,
                    m.completed_at,
                    m.id
                ],
            )? != 1
            {
                return Err(internal("无法保存投递状态"));
            }
            // Sharing may have been disabled or the link revoked during network I/O.
            let mut saved = db.query_row("SELECT * FROM messages WHERE id=?", [m.id], message)?;
            attach_share(&mut saved, &settings::read_settings(db)?);
            // A replacement link belongs only to the administrator who rotated it.
            if saved.share_url != m.share_url {
                saved.share_url = None;
                saved.share_expires_at = None;
            }
            Ok(saved)
        })
        .await
    }

    pub async fn retry(&self, scope: Scope, uuid: String) -> Result<(String, usize)> {
        self.retry_selected(scope, uuid, None).await
    }

    pub async fn retry_selected(
        &self,
        scope: Scope,
        uuid: String,
        ids: Option<Vec<i64>>,
    ) -> Result<(String, usize)> {
        if uuid::Uuid::parse_str(&uuid).is_err() {
            return Err(NO_MESSAGE);
        }
        if let Some(ids) = &ids
            && (!(1..=16).contains(&ids.len())
                || ids.iter().any(|id| *id <= 0)
                || ids.iter().collect::<HashSet<_>>().len() != ids.len())
        {
            return Err(invalid("请指定 1 至 16 个不同的消息编号"));
        }
        let limits = self.limits.clone();
        self.run(move |db| {
            let tx = db.transaction()?;
            let cfg = settings::read_settings(&tx)?;
            let grant = scope.grant(&tx, Action::Retry, &limits, cfg.rpm)?;
            let owner = grant.channel_id;
            if !cfg.persist {
                return Err(invalid("批次重试需要开启消息记录"));
            }
            let rows = tx
                .prepare(
                    "SELECT * FROM messages
                     WHERE batch=?1 AND (?2 IS NULL OR owner_id=?2)
                     AND (?3 IS NULL OR issuer_hash=?3) ORDER BY id",
                )?
                .query_map(params![uuid, owner, scope.issuer()], |r| {
                    let owner: i64 = r.get("owner_id")?;
                    let guard: Option<String> = r.get(if matches!(scope, Scope::All) {
                        "route_guard"
                    } else {
                        "retry_guard"
                    })?;
                    Ok((message(r)?, owner, guard))
                })?
                .collect::<sql::Result<Vec<_>>>()?;
            if rows.is_empty() {
                return Err(NO_MESSAGE);
            }
            let mut targets = Vec::new();
            let mut originals = Vec::new();
            for (m, owner, guard) in rows {
                if matches!(m.status.as_str(), "queued" | "pending") {
                    return Err(Error(StatusCode::CONFLICT, "批次仍在投递"));
                }
                if ids
                    .as_ref()
                    .is_some_and(|selected| !selected.contains(&m.id))
                    || m.failure_kind.as_deref() != Some("rejected")
                    || m.retry_uuid.is_some()
                {
                    continue;
                }
                let ch = checked_target(&tx, &scope, &m, owner, guard.as_deref())?;
                originals.push(m.id);
                targets.push((ch, m.body, owner));
            }
            if ids
                .as_ref()
                .is_some_and(|selected| targets.len() != selected.len())
            {
                return Err(Error(
                    StatusCode::CONFLICT,
                    "所选项目已被重试、删除或不可重试，请刷新批次",
                ));
            }
            if targets.is_empty() {
                return Err(Error(StatusCode::CONFLICT, "没有可重试的明确失败项"));
            }
            check_queue(&tx, targets.len())?;
            // Mark the source rows and enqueue the new batch atomically.
            let batch = create_batch(&tx, &scope, grant, &cfg, targets, true, None)?;
            tx.execute(
                "UPDATE messages SET retry_of=? WHERE batch=?",
                params![uuid, batch.uuid],
            )?;
            for id in originals {
                tx.execute(
                    "UPDATE messages SET retry_uuid=? WHERE id=?",
                    params![batch.uuid, id],
                )?;
            }
            tx.commit()?;
            Ok((batch.uuid, batch.jobs.len()))
        })
        .await
    }

    pub async fn status(&self, scope: Scope, uuid: String) -> Result<BatchStatus> {
        let limits = self.limits.clone();
        self.run(move |db| {
            let tx = db.transaction()?;
            let cfg = settings::read_settings(&tx)?;
            let grant = scope.grant(&tx, Action::Status, &limits, cfg.rpm)?;
            let id = grant.channel_id;
            if uuid::Uuid::parse_str(&uuid).is_err() {
                return Err(NO_MESSAGE);
            }
            let mut stmt = tx.prepare(
                "SELECT * FROM messages WHERE batch=?1 AND (?2 IS NULL OR owner_id=?2)
                 AND (?3 IS NULL OR issuer_hash=?3) ORDER BY id",
            )?;
            let rows = stmt
                .query_map(params![uuid, id, scope.issuer()], |r| {
                    let owner: Option<i64> = r.get("owner_id")?;
                    let guard: Option<String> = r.get("route_guard")?;
                    Ok((message(r)?, owner, guard))
                })?
                .collect::<sql::Result<Vec<_>>>()?;
            drop(stmt);
            let mut messages = Vec::with_capacity(rows.len());
            let mut retryable_ids = Vec::new();
            let can_retry = matches!(scope, Scope::All)
                && cfg.persist
                && rows
                    .iter()
                    .all(|(m, _, _)| !matches!(m.status.as_str(), "pending" | "queued"));
            for (mut m, owner, guard) in rows {
                if can_retry
                    && m.failure_kind.as_deref() == Some("rejected")
                    && m.retry_uuid.is_none()
                    && let Some(owner) = owner
                    && checked_target(&tx, &scope, &m, owner, guard.as_deref()).is_ok()
                {
                    retryable_ids.push(m.id);
                }
                attach_share(&mut m, &cfg);
                messages.push(m);
            }
            if messages.is_empty() {
                return Err(NO_MESSAGE);
            }
            let (removed, removed_failed) = tx.query_row(
                "SELECT coalesce(sum(total),0),coalesce(sum(failed),0) FROM removed_results
                 WHERE batch=?1 AND (?2 IS NULL OR owner_id=?2)",
                params![uuid, id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            tx.commit()?;
            Ok(BatchStatus {
                uuid,
                retryable_ids,
                items: messages,
                removed,
                removed_failed,
            })
        })
        .await
    }
}
