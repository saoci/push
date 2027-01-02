use super::*;
use crate::{
    auth::{self, Action, DENIED, Grant, Scope},
    delivery,
    input::{Body, Input, Plan},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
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

// Capture both revisions in the same transaction as recipient selection.
#[derive(Clone, Copy)]
pub(super) struct Owner {
    id: i64,
    revision: i64,
}

impl From<&Channel> for Owner {
    fn from(ch: &Channel) -> Self {
        Self {
            id: ch.id,
            revision: ch.revision,
        }
    }
}

pub(super) async fn resolve(
    db: &Transaction<'_>,
    channel_id: Option<i64>,
    plan: &Plan,
    persist: bool,
) -> Result<Vec<(Channel, String, Owner)>> {
    let requested = if let Some(id) = channel_id {
        let ch = by_id(db, id).await?;
        if !plan.names.is_empty() && (plan.names.len() != 1 || plan.names[0] != ch.name) {
            return Err(DENIED);
        }
        vec![ch]
    } else if plan.names.is_empty() {
        let default = db
            .query_one("SELECT id FROM channels WHERE is_default", &[])
            .await?
            .try_get(0)?;
        vec![by_id(db, default).await?]
    } else {
        channels::by_names(db, &plan.names).await?
    };
    let member_ids = requested
        .iter()
        .flat_map(|ch| ch.members.iter().map(|m| m.id))
        .collect::<Vec<_>>();
    let members = channels::by_ids(db, &member_ids).await?;
    let mut jobs = Vec::new();
    let mut seen = delivery::Recipients::default();
    let mut add = |ch: Channel, to: String, owner: Owner| -> Result<()> {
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
        let owner = Owner::from(&ch);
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
                add(members.get(&m.id).ok_or(MISSING)?.clone(), to, owner)?;
            }
        } else {
            add(ch, plan.body.to.clone(), owner)?;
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

async fn check_queue(tx: &Transaction<'_>, count: usize) -> Result<()> {
    let waiting: i64 = tx
        .query_one("SELECT count(*) FROM messages WHERE queued", &[])
        .await?
        .try_get(0)?;
    if waiting + count as i64 > 1024 {
        return Err(Error(StatusCode::TOO_MANY_REQUESTS, "队列已满，请稍后重试"));
    }
    Ok(())
}

async fn admission(
    tx: &Transaction<'_>,
    queued: bool,
    count: usize,
    capacity: Arc<Semaphore>,
) -> Result<Option<OwnedSemaphorePermit>> {
    if queued {
        check_queue(tx, count).await?;
        Ok(None)
    } else {
        let permits = capacity
            .try_acquire_many_owned(count as u32)
            .map_err(|_| Error(StatusCode::TOO_MANY_REQUESTS, "当前推送较多，请稍后重试"))?;
        Ok(Some(permits))
    }
}

async fn insert_message(
    tx: &Transaction<'_>,
    msg: &Message,
    owner: Owner,
    channel_rev: i64,
    link: Option<&str>,
    scope: &Scope,
) -> Result<i64> {
    let guards = retry_guards(scope, msg, owner, channel_rev);
    let row = tx.query_one(
        "INSERT INTO messages(
            channel_id,channel,kind,title,content,description,render_mode,url,
            recipient,batch,owner_id,link,queued,created_at,retry_guard,issuer_hash,route_guard,share_expires_at
         ) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18)
         RETURNING id",
        &[
            &msg.channel_id,
            &msg.channel,
            &msg.kind,
            &msg.title,
            &msg.content,
            &msg.description,
            &msg.render_mode,
            &msg.url,
            &msg.to,
            &msg.uuid,
            &owner.id,
            &link,
            &(msg.status == "queued"),
            &msg.created_at,
            &guards.0,
            &scope.issuer(),
            &guards.1,
            &msg.share_expires_at,
        ],
    ).await?;
    Ok(row.try_get(0)?)
}

// Bind retries to the issuing token and both route versions. Changing a
// group, credentials or the default recipient must never retarget old data.
fn retry_guards(
    scope: &Scope,
    msg: &Message,
    owner: Owner,
    channel_rev: i64,
) -> (Option<String>, String) {
    let batch = &msg.uuid;
    let channel = msg.channel_id;
    let Owner {
        id: owner,
        revision: owner_rev,
    } = owner;
    let guard = |key: &str| {
        auth::digest(&format!(
            "{key}:{batch}:{channel}:{owner}:{channel_rev}:{owner_rev}"
        ))
    };
    let admin = guard("admin");
    let issuer = match scope {
        Scope::All => Some(admin.clone()),
        Scope::Global(hash) | Scope::Channel(hash) | Scope::Named(hash) => Some(guard(hash)),
        _ => None,
    };
    (issuer, admin)
}

async fn retry_channels(db: &Transaction<'_>, rows: &[Row]) -> Result<HashMap<i64, Channel>> {
    let mut ids = Vec::new();
    for row in rows {
        if row.try_get::<_, Option<&str>>("failure_kind")? == Some("rejected")
            && row.try_get::<_, Option<&str>>("retry_uuid")?.is_none()
        {
            ids.push(row.try_get("channel_id")?);
            ids.extend(row.try_get::<_, Option<i64>>("owner_id")?);
        }
    }
    channels::by_ids(db, &ids).await
}

// The console and token APIs use independent proofs for the same route.
// Check both the destination channel and its group before enqueueing.
fn checked_target<'a>(
    channels: &'a HashMap<i64, Channel>,
    scope: &Scope,
    m: &Message,
    owner: i64,
    guard: Option<&str>,
) -> Result<(&'a Channel, Owner)> {
    let (Some(ch), Some(group)) = (channels.get(&m.channel_id), channels.get(&owner)) else {
        return Err(Error(StatusCode::CONFLICT, "原通道已删除，无法重试"));
    };
    let expected = retry_guards(scope, m, Owner::from(group), ch.revision).0;
    if guard.is_none() || guard != expected.as_deref() {
        let reason = if matches!(scope, Scope::All) {
            "原通道或群组已变更，或旧记录缺少配置版本，无法安全重试"
        } else {
            "请使用原推送令牌重试，通道或群组变更后不支持重试"
        };
        return Err(Error(StatusCode::CONFLICT, reason));
    }
    if !ch.enabled || !group.enabled {
        return Err(Error(StatusCode::CONFLICT, "原通道已停用"));
    }
    Ok((ch, Owner::from(group)))
}

async fn create_batch(
    tx: &Transaction<'_>,
    scope: &Scope,
    grant: Grant,
    cfg: &Settings,
    targets: Vec<(Channel, Body, Owner)>,
    queued: bool,
    permits: Option<OwnedSemaphorePermit>,
) -> Result<Batch> {
    let uuid = uuid::Uuid::new_v4().to_string();
    let created_at = now();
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
            message.id = insert_message(
                tx,
                &message,
                owner,
                channel.revision,
                link.as_deref(),
                scope,
            )
            .await?;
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

    async fn lookup(&self, db: &Transaction<'_>) -> Result<Option<(String, Vec<Message>)>> {
        // Do not expire the reservation while any delivery is still in flight.
        db.execute(
            "DELETE FROM idempotency WHERE key_hash=$1 AND expires_at<=$2
             AND NOT EXISTS(SELECT 1 FROM messages WHERE batch=idempotency.batch AND status='pending')",
            &[&self.key_hash, &now()],
        ).await?;
        let Some(old) = db
            .query_opt(
                "SELECT batch,fingerprint FROM idempotency WHERE key_hash=$1",
                &[&self.key_hash],
            )
            .await?
        else {
            return Ok(None);
        };
        let uuid: String = old.try_get(0)?;
        if old.try_get::<_, &str>(1)? != self.fingerprint {
            return Err(Error(StatusCode::CONFLICT, "该幂等键已用于不同请求"));
        }
        let mut items = db
            .query(
                "SELECT * FROM messages WHERE batch=$1 AND NOT EXISTS(
                 SELECT 1 FROM removed_results WHERE batch=$1
             ) ORDER BY id",
                &[&uuid],
            )
            .await?
            .iter()
            .map(message)
            .collect::<Result<Vec<_>>>()?;
        for m in &mut items {
            // Never return raw link keys or expose new, admin-regenerated links.
            m.share_url = None;
            m.share_expires_at = None;
        }
        Ok(Some((uuid, items)))
    }

    async fn save(self, db: &Transaction<'_>, uuid: &str, hours: u32) -> Result<()> {
        db.execute(
            "INSERT INTO idempotency(key_hash,fingerprint,batch,expires_at)
             VALUES($1,$2,$3,$4)",
            &[
                &self.key_hash,
                &self.fingerprint,
                &uuid,
                &(now() + i64::from(hours) * 3600),
            ],
        )
        .await?;
        Ok(())
    }
}

// A group's revision includes membership and recipient edits. Each of the
// underlying channels can also change its destination independently.
pub(super) async fn route_versions(
    db: &Transaction<'_>,
    channel_id: Option<i64>,
) -> Result<Option<String>> {
    let Some(id) = channel_id else {
        return Ok(None);
    };
    Ok(db
        .query_one(
            "SELECT string_agg(id::text || ':' || revision::text, ',' ORDER BY id)
         FROM channels WHERE id=$1 OR id IN (SELECT member_id FROM members WHERE owner_id=$1)",
            &[&id],
        )
        .await?
        .try_get(0)?)
}

// Check a fixed route and reserve all its recipients in the same transaction.
// A default route is deliberately resolved at admission time.
pub(super) async fn reserve_notification(
    db: &Transaction<'_>,
    channel_id: Option<i64>,
    versions: Option<String>,
    cfg: &Settings,
    mut input: Input,
    capacity: Arc<Semaphore>,
) -> Result<Batch> {
    if channel_id.is_some() {
        if versions.is_none() {
            return Err(invalid("告警缺少通道配置版本，已取消投递"));
        }
        if versions != route_versions(db, channel_id).await? {
            return Err(invalid("原通道、群组或其成员已变更，已取消投递"));
        }
    }
    let grant = Grant {
        channel_id,
        can_status: true,
        private: false,
    };
    input.asynchronous = cfg.persist;
    reserve_targets(
        db,
        &Scope::All,
        grant,
        cfg,
        input.normalize(false)?,
        capacity,
    )
    .await
}

pub(super) async fn reserve_targets(
    tx: &Transaction<'_>,
    scope: &Scope,
    grant: Grant,
    cfg: &Settings,
    plan: Plan,
    capacity: Arc<Semaphore>,
) -> Result<Batch> {
    let targets = resolve(tx, grant.channel_id, &plan, cfg.persist).await?;
    let permits = admission(tx, plan.queued, targets.len(), capacity).await?;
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
    create_batch(tx, scope, grant, cfg, targets, plan.queued, permits).await
}

const BATCH_QUERY: &str = "SELECT * FROM messages WHERE batch=$1
     AND ($2::bigint IS NULL OR owner_id=$2)
     AND ($3::text IS NULL OR issuer_hash=$3) ORDER BY id";

impl Db {
    pub async fn reserve(
        &self,
        scope: Scope,
        plan: Plan,
        capacity: Arc<Semaphore>,
    ) -> Result<Batch> {
        let limits = self.limits.clone();
        let idempotency = Idempotency::from_plan(&scope, &plan)?;
        self.run(async move |tx| {
            let cfg = settings::read_settings(tx).await?;
            let grant = scope.grant(tx, Action::Send, &limits, cfg.rpm).await?;
            if grant.private && !plan.body.to.is_empty() {
                return Err(Error(StatusCode::FORBIDDEN, "通道令牌仅能向预设接收人发送"));
            }
            if let Some(key) = &idempotency {
                if let Some((uuid, items)) = key.lookup(tx).await? {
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
            let batch = reserve_targets(tx, &scope, grant, &cfg, plan, capacity).await?;
            if let Some(key) = idempotency {
                key.save(tx, &batch.uuid, cfg.idempotency_hours).await?;
            }
            Ok(batch)
        })
        .await
    }

    // Claim one row before any network I/O. A crash after this point leaves an
    // uncertain delivery, which startup records as failed instead of duplicating it.
    pub async fn claim(&self) -> Result<Option<Job>> {
        self.run(async |tx| {
            let Some(row) = tx
                .query_opt(
                    "UPDATE messages SET queued=false WHERE id=(
                     SELECT id FROM messages WHERE queued ORDER BY id LIMIT 1 FOR UPDATE SKIP LOCKED
                 ) RETURNING *",
                    &[],
                )
                .await?
            else {
                return Ok(None);
            };
            let mut m = message(&row)?;
            let channel = by_id(tx, m.channel_id).await?;
            attach_share(&mut m, &settings::read_settings(tx).await?);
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
        self.run(async move |db| {
            let row = db
                .query_opt(
                    "UPDATE messages SET status=$1,error=$2,failure_kind=$3,duration_ms=$4,
                        completed_at=$5
                     WHERE id=$6 AND status='pending' AND NOT queued RETURNING *",
                    &[
                        &m.status,
                        &m.error,
                        &m.failure_kind,
                        &m.duration_ms,
                        &m.completed_at,
                        &m.id,
                    ],
                )
                .await?
                .ok_or_else(|| internal("无法保存投递状态"))?;
            // Sharing may have been disabled or the link revoked during network I/O.
            let mut saved = message(&row)?;
            attach_share(&mut saved, &settings::read_settings(db).await?);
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
        self.run(async move |tx| {
            let cfg = settings::read_settings(tx).await?;
            let grant = scope.grant(tx, Action::Retry, &limits, cfg.rpm).await?;
            let owner = grant.channel_id;
            if !cfg.persist {
                return Err(invalid("批次重试需要开启消息记录"));
            }
            let rows = tx
                .query(BATCH_QUERY, &[&uuid, &owner, &scope.issuer()])
                .await?;
            if rows.is_empty() {
                return Err(NO_MESSAGE);
            }
            let mut targets = Vec::new();
            let mut originals = Vec::new();
            let channels = retry_channels(tx, &rows).await?;
            for row in rows {
                let m = message(&row)?;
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
                let owner = row.try_get("owner_id")?;
                let guard = row.try_get(if matches!(scope, Scope::All) {
                    "route_guard"
                } else {
                    "retry_guard"
                })?;
                let (ch, owner) = checked_target(&channels, &scope, &m, owner, guard)?;
                originals.push(m.id);
                targets.push((ch.clone(), m.body, owner));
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
            check_queue(tx, targets.len()).await?;
            // Mark the source rows and enqueue the new batch atomically.
            let batch = create_batch(tx, &scope, grant, &cfg, targets, true, None).await?;
            tx.execute(
                "UPDATE messages SET retry_of=$1 WHERE batch=$2",
                &[&uuid, &batch.uuid],
            )
            .await?;
            tx.execute(
                "UPDATE messages SET retry_uuid=$1 WHERE id=ANY($2)",
                &[&batch.uuid, &originals],
            )
            .await?;
            Ok((batch.uuid, batch.jobs.len()))
        })
        .await
    }

    pub async fn status(&self, scope: Scope, uuid: String) -> Result<BatchStatus> {
        let limits = self.limits.clone();
        self.run(async move |tx| {
            let cfg = settings::read_settings(tx).await?;
            let grant = scope.grant(tx, Action::Status, &limits, cfg.rpm).await?;
            let id = grant.channel_id;
            if uuid::Uuid::parse_str(&uuid).is_err() {
                return Err(NO_MESSAGE);
            }
            let rows = tx
                .query(BATCH_QUERY, &[&uuid, &id, &scope.issuer()])
                .await?;
            let channels = if matches!(scope, Scope::All) && cfg.persist {
                retry_channels(tx, &rows).await?
            } else {
                HashMap::new()
            };
            let rows = rows
                .iter()
                .map(|r| {
                    let owner: Option<i64> = r.try_get("owner_id")?;
                    let guard: Option<String> = r.try_get("route_guard")?;
                    Ok((message(r)?, owner, guard))
                })
                .collect::<Result<Vec<_>>>()?;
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
                    && checked_target(&channels, &scope, &m, owner, guard.as_deref()).is_ok()
                {
                    retryable_ids.push(m.id);
                }
                attach_share(&mut m, &cfg);
                messages.push(m);
            }
            if messages.is_empty() {
                return Err(NO_MESSAGE);
            }
            let removed = tx
                .query_one(
                    "SELECT coalesce(sum(total),0)::bigint,coalesce(sum(failed),0)::bigint
                     FROM removed_results WHERE batch=$1 AND ($2::bigint IS NULL OR owner_id=$2)",
                    &[&uuid, &id],
                )
                .await?;
            Ok(BatchStatus {
                uuid,
                retryable_ids,
                items: messages,
                removed: removed.try_get(0)?,
                removed_failed: removed.try_get(1)?,
            })
        })
        .await
    }
}
