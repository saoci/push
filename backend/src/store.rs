pub mod backup;
pub mod dns;
pub mod hooks;
pub mod monitors;
pub mod templates;
pub mod tokens;
use crate::{Error, Result, internal, invalid};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use tokio_postgres::{Row, Transaction};
mod postgres;
pub use postgres::Db;

const MISSING: Error = Error(StatusCode::NOT_FOUND, "通道不存在");
const DUPLICATE: Error = Error(StatusCode::CONFLICT, "通道名称已存在");

impl From<tokio_postgres::Error> for Error {
    fn from(err: tokio_postgres::Error) -> Self {
        if err.code() == Some(&tokio_postgres::error::SqlState::UNIQUE_VIOLATION) {
            return match err.as_db_error().and_then(|e| e.constraint()) {
                Some("channels_name_key") => DUPLICATE,
                Some("dns_accounts_name_key") => Error(StatusCode::CONFLICT, "DNS 账号名称已存在"),
                _ => Error(StatusCode::CONFLICT, "记录已存在"),
            };
        }
        if err.code() == Some(&tokio_postgres::error::SqlState::CHARACTER_NOT_IN_REPERTOIRE) {
            return invalid("文本包含无效字符");
        }
        // Server error details can include the offending row or query values.
        let code = err.code().map_or("unknown", |state| state.code());
        eprintln!("PostgreSQL operation failed (SQLSTATE {code})");
        internal("数据库操作失败")
    }
}

mod channel_ops;
mod channels;
mod dispatch;
use crate::input::Body;
pub use dispatch::{BatchStatus, Job};
const NO_MESSAGE: Error = Error(StatusCode::NOT_FOUND, "消息不存在");
mod settings;
use channels::by_id;
pub use channels::{Channel, Edit};
pub use settings::{GithubBinding, LoginMethods, Settings, SiteInfo};

#[derive(Default, Clone, Serialize)]
pub struct Message {
    pub id: i64,
    pub channel_id: i64,
    pub channel: String,
    pub kind: String,
    #[serde(flatten)]
    pub body: Body,
    pub uuid: String,
    pub share_url: Option<String>,
    pub created_at: i64,
    pub status: String,
    pub error: Option<String>,
    pub failure_kind: Option<String>,
    pub retry_uuid: Option<String>,
    pub retry_of: Option<String>,
    pub completed_at: Option<i64>,
    pub duration_ms: Option<i64>,
    pub diagnostic: Option<crate::delivery::Diagnostic>,
    pub share_expires_at: Option<i64>,
}

mod history;
pub use history::{Breakdown, Filter, History};
#[derive(Serialize, Default, Clone)]
pub struct Counts {
    pub total: i64,
    pub success: i64,
    pub failed: i64,
}

fn message(row: &Row) -> Result<Message> {
    let mut msg = Message {
        id: row.try_get("id")?,
        channel_id: row.try_get("channel_id")?,
        channel: row.try_get("channel")?,
        kind: row.try_get("kind")?,
        body: Body {
            title: row.try_get("title")?,
            content: row.try_get("content")?,
            description: row.try_get("description")?,
            render_mode: row.try_get("render_mode")?,
            url: row.try_get("url")?,
            to: row.try_get("recipient")?,
        },
        uuid: row.try_get("batch")?,
        share_url: row.try_get("link")?,
        created_at: row.try_get("created_at")?,
        status: if row.try_get::<_, bool>("queued")? {
            "queued".into()
        } else {
            row.try_get("status")?
        },
        error: row.try_get("error")?,
        failure_kind: row.try_get("failure_kind")?,
        retry_uuid: row.try_get("retry_uuid")?,
        retry_of: row.try_get("retry_of")?,
        completed_at: row.try_get("completed_at")?,
        duration_ms: row.try_get("duration_ms")?,
        share_expires_at: row.try_get("share_expires_at")?,
        diagnostic: None,
    };
    msg.diagnose();
    Ok(msg)
}

impl Message {
    fn diagnose(&mut self) {
        self.diagnostic = self.failure_kind.as_deref().map(|failure| {
            crate::delivery::diagnostic(
                &self.kind,
                failure,
                self.error.as_deref().unwrap_or_default(),
            )
        });
    }
}

pub(crate) fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

impl std::ops::Deref for Message {
    type Target = Body;
    fn deref(&self) -> &Body {
        &self.body
    }
}

fn attach_share(m: &mut Message, cfg: &Settings) {
    m.share_url = m
        .share_url
        .take()
        .filter(|_| cfg.share && m.share_expires_at.is_none_or(|t| t > now()))
        .map(|key| format!("{}/message/{key}", cfg.base_url));
}

impl Db {
    pub async fn stats(&self, edges: Vec<i64>) -> Result<Vec<Counts>> {
        if edges.len() < 2 {
            return Ok(vec![]);
        }
        self.read(async move |db| {
            let (starts, ends) = (&edges[..edges.len() - 1], &edges[1..]);
            db.query(
                "SELECT count(m.id), count(*) FILTER (WHERE m.status='success'),
                        count(*) FILTER (WHERE m.status='failed')
                 FROM unnest($1::bigint[], $2::bigint[]) WITH ORDINALITY AS d(lo,hi,idx)
                 LEFT JOIN messages m ON m.created_at>=d.lo AND m.created_at<d.hi
                 GROUP BY d.idx ORDER BY d.idx",
                &[&starts, &ends],
            )
            .await?
            .iter()
            .map(|r| {
                Ok(Counts {
                    total: r.try_get(0)?,
                    success: r.try_get(1)?,
                    failed: r.try_get(2)?,
                })
            })
            .collect()
        })
        .await
    }

    pub async fn detail(&self, id: i64) -> Result<Message> {
        self.read(async move |db| {
            let row = db
                .query_opt("SELECT * FROM messages WHERE id=$1", &[&id])
                .await?
                .ok_or(NO_MESSAGE)?;
            let mut m = message(&row)?;
            attach_share(&mut m, &settings::read_settings(db).await?);
            Ok(m)
        })
        .await
    }

    pub async fn shared(&self, link: String) -> Result<Message> {
        self.read(async move |db| {
            if link.len()!=64 {return Err(NO_MESSAGE);}
            let row = db.query_opt(
                "SELECT * FROM messages WHERE link=$1 AND (share_expires_at IS NULL OR share_expires_at>$2)
                 AND (SELECT share FROM settings WHERE id=1)", &[&link,&now()]
            ).await?.ok_or(NO_MESSAGE)?;
            message(&row)
        }).await
    }

    pub async fn share(&self, id: i64, hours: Option<u32>) -> Result<Message> {
        if hours.is_some_and(|hours| hours > 87600) {
            return Err(invalid("分享有效期最多 87600 小时，0 表示长期有效"));
        }
        self.run(async move |tx| {
            let cfg = settings::read_settings(tx).await?;
            if hours.is_some() && (!cfg.persist || !cfg.share) {
                return Err(invalid("请先启用消息记录与分享"));
            }
            // An unclaimed job must keep its original link until claim().
            if hours.is_some()
                && tx
                    .query_one(
                        "SELECT EXISTS(SELECT 1 FROM messages WHERE id=$1 AND queued)",
                        &[&id],
                    )
                    .await?
                    .try_get::<_, bool>(0)?
            {
                return Err(Error(
                    StatusCode::CONFLICT,
                    "消息正在排队，请待开始投递后再生成分享链接",
                ));
            }
            let key = hours.map(|_| crate::auth::random_key()).transpose()?;
            let expires = hours
                .filter(|&n| n > 0)
                .map(|n| now() + i64::from(n) * 3600);
            let row = tx
                .query_opt(
                    "UPDATE messages SET link=$1,share_expires_at=$2 WHERE id=$3 RETURNING *",
                    &[&key, &expires, &id],
                )
                .await?
                .ok_or(NO_MESSAGE)?;
            let mut m = message(&row)?;
            attach_share(&mut m, &cfg);
            Ok(m)
        })
        .await
    }

    pub async fn delete_messages(&self, id: Option<i64>, days: u32) -> Result<usize> {
        self.run(async move |db| {
            let before = (days > 0).then(|| now() - i64::from(days) * 86400);
            Ok(db
                .execute(
                    "DELETE FROM messages WHERE status<>'pending' AND ($1::bigint IS NULL OR id=$1)
                 AND ($2::bigint IS NULL OR created_at<$2)",
                    &[&id, &before],
                )
                .await? as usize)
        })
        .await
    }
}
