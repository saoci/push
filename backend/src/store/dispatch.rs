use super::*;
use crate::{
    auth::{DENIED, Scope},
    delivery,
    input::{Body, Plan},
};
use std::{collections::HashMap, sync::Arc};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

pub struct Job {
    pub channel: Channel,
    pub message: Message,
}
pub struct Batch {
    pub jobs: Vec<Job>,
    pub uuid: String,
    pub permits: Option<OwnedSemaphorePermit>,
}

fn resolve(
    db: &sql::Connection,
    scope: &Scope,
    plan: &Plan,
) -> Result<Vec<(Channel, String, i64)>> {
    let requested = if let Some(id) = scope.channel(db)? {
        let ch = by_id(db, id)?;
        if !plan.names.is_empty() && (plan.names.len() != 1 || plan.names[0] != ch.name) {
            return Err(DENIED);
        }
        if matches!(scope, Scope::Channel(_)) && !plan.body.to.is_empty() {
            return Err(Error(StatusCode::FORBIDDEN, "通道令牌仅能向预设接收人发送"));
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
    let mut seen = HashMap::new();
    let mut add = |ch: Channel, to: String, owner: i64| -> Result<()> {
        if !ch.enabled {
            return Err(invalid("所选通道或群组成员已停用"));
        }
        delivery::validate_recipient(&ch, &to)?;
        if let Some(prev) = seen.insert(ch.id, to.clone()) {
            if prev != to {
                return Err(invalid("同一通道指定了不同的接收人"));
            }
            return Ok(());
        }
        if jobs.len() >= 16 {
            return Err(invalid("展开群组后最多发送到 16 个通道"));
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
            recipient,batch,owner_id,link,queued,created_at,retry_guard
         ) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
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
    let key = match scope {
        Scope::Global(hash) | Scope::Channel(hash) => hash,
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

fn create_batch(
    tx: &sql::Transaction,
    scope: &Scope,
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
            error: None,
            failure_kind: None,
            retry_uuid: None,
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
    })
}

pub struct BatchStatus {
    pub items: Vec<Message>,
    pub removed: i64,
    pub removed_failed: i64,
}

impl Db {
    pub async fn reserve(
        &self,
        scope: Scope,
        plan: Plan,
        capacity: Arc<Semaphore>,
    ) -> Result<Batch> {
        self.run(move |db| {
            let tx = db.transaction()?;
            let cfg = settings::read_settings(&tx)?;
            let targets = resolve(&tx, &scope, &plan)?;
            let needs_storage = plan.queued || targets.iter().any(|(ch, _, _)| ch.kind == "inbox");
            if !cfg.persist && needs_storage {
                return Err(invalid("异步推送和本地收件箱需要开启消息记录"));
            }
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
            let batch = create_batch(&tx, &scope, &cfg, targets, plan.queued, permits)?;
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
        if m.id == 0 {
            return Ok(m);
        }
        self.run(move |db| {
            if db.execute(
                "UPDATE messages SET status=?,error=?,failure_kind=? WHERE id=? AND status='pending' AND queued=0",
                params![m.status, m.error, m.failure_kind, m.id],
            )? != 1
            {
                return Err(internal("无法保存投递状态"));
            }
            Ok(m)
        })
        .await
    }

    pub async fn retry(&self, scope: Scope, uuid: String) -> Result<(String, usize)> {
        self.run(move |db| {
            let tx = db.transaction()?;
            let owner = scope.channel(&tx)?;
            let cfg = settings::read_settings(&tx)?;
            if !cfg.persist {
                return Err(invalid("批次重试需要开启消息记录"));
            }
            let rows = tx
                .prepare(
                    "SELECT * FROM messages
                     WHERE batch=?1 AND (?2 IS NULL OR owner_id=?2) ORDER BY id",
                )?
                .query_map(params![uuid, owner], |r| {
                    let owner: i64 = r.get("owner_id")?;
                    let guard: Option<String> = r.get("retry_guard")?;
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
                if m.failure_kind.as_deref() != Some("rejected") || m.retry_uuid.is_some() {
                    continue;
                }
                if guard.is_none() || guard != retry_guard(&tx, &scope, &uuid, m.channel_id, owner)?
                {
                    return Err(Error(
                        StatusCode::CONFLICT,
                        "请使用原推送令牌重试，通道或群组变更后不支持重试",
                    ));
                }
                let ch = by_id(&tx, m.channel_id)?;
                if !ch.enabled || (owner != ch.id && !by_id(&tx, owner)?.enabled) {
                    return Err(Error(StatusCode::CONFLICT, "原通道已停用"));
                }
                originals.push(m.id);
                targets.push((ch, m.body, owner));
            }
            if targets.is_empty() {
                return Err(Error(StatusCode::CONFLICT, "没有可重试的明确失败项"));
            }
            check_queue(&tx, targets.len())?;
            // Mark the source rows and enqueue the new batch atomically.
            let batch = create_batch(&tx, &scope, &cfg, targets, true, None)?;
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
        self.run(move |db| {
            let id = scope.channel(db)?;
            if uuid::Uuid::parse_str(&uuid).is_err() {
                return Err(NO_MESSAGE);
            }
            let mut stmt = db.prepare(
                "SELECT * FROM messages WHERE batch=?1 AND (?2 IS NULL OR owner_id=?2) ORDER BY id",
            )?;
            let messages = stmt
                .query_map(params![uuid, id], message)?
                .collect::<sql::Result<Vec<_>>>()?;
            if messages.is_empty() {
                return Err(NO_MESSAGE);
            }
            let (removed, removed_failed) = db.query_row(
                "SELECT coalesce(sum(total),0),coalesce(sum(failed),0) FROM removed_results
                 WHERE batch=?1 AND (?2 IS NULL OR owner_id=?2)",
                params![uuid, id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            Ok(BatchStatus {
                items: messages,
                removed,
                removed_failed,
            })
        })
        .await
    }
}
