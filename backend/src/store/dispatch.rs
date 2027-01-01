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

fn admission(
    tx: &sql::Transaction,
    queued: bool,
    count: usize,
    capacity: Arc<Semaphore>,
) -> Result<Option<OwnedSemaphorePermit>> {
    if queued {
        let waiting: i64 =
            tx.query_row("SELECT count(*) FROM messages WHERE queued=1", [], |r| {
                r.get(0)
            })?;
        if waiting + count as i64 > 1024 {
            return Err(Error(StatusCode::TOO_MANY_REQUESTS, "队列已满，请稍后重试"));
        }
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
) -> Result<i64> {
    tx.execute(
        "INSERT INTO messages(
            channel_id,channel,kind,title,content,description,render_mode,url,
            recipient,batch,owner_id,link,queued,created_at
         ) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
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
            msg.created_at
        ],
    )?;
    Ok(tx.last_insert_rowid())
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
            let uuid = uuid::Uuid::new_v4().to_string();
            let created_at = tx.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
            let mut jobs = Vec::with_capacity(targets.len());
            for (channel, to, owner) in targets {
                let link = (cfg.share && cfg.persist)
                    .then(crate::auth::random_key)
                    .transpose()?;
                let mut message = Message {
                    id: 0,
                    channel_id: channel.id,
                    channel: channel.name.clone(),
                    kind: channel.kind.clone(),
                    body: Body {
                        to,
                        ..plan.body.clone()
                    },
                    uuid: uuid.clone(),
                    share_url: link
                        .as_ref()
                        .map(|key| format!("{}/message/{key}", cfg.base_url)),
                    created_at,
                    status: if plan.queued { "queued" } else { "pending" }.into(),
                    error: None,
                };
                if cfg.persist {
                    message.id = insert_message(&tx, &message, owner, link.as_deref())?;
                }
                jobs.push(Job { channel, message });
            }
            tx.commit()?;
            Ok(Batch {
                jobs,
                uuid,
                permits,
            })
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

    pub async fn finish(&self, mut m: Message, err: Option<String>) -> Result<Message> {
        m.status = if err.is_some() { "failed" } else { "success" }.into();
        m.error = err;
        if m.id == 0 {
            return Ok(m);
        }
        self.run(move |db| {
            if db.execute(
                "UPDATE messages SET status=?,error=? WHERE id=? AND status='pending' AND queued=0",
                params![m.status, m.error, m.id],
            )? != 1
            {
                return Err(internal("无法保存投递状态"));
            }
            Ok(m)
        })
        .await
    }

    pub async fn status(&self, scope: Scope, uuid: String) -> Result<Vec<Message>> {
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
            Ok(messages)
        })
        .await
    }
}
