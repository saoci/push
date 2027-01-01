pub mod backup;
pub mod hooks;
pub mod templates;
pub mod tokens;
use crate::{Error, Result, internal, invalid};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use tokio_rusqlite::{Connection, OptionalExtension, params, rusqlite as sql};

const MISSING: Error = Error(StatusCode::NOT_FOUND, "通道不存在");
const DUPLICATE: Error = Error(StatusCode::CONFLICT, "通道名称已存在");

impl From<sql::Error> for Error {
    fn from(err: sql::Error) -> Self {
        if err.sqlite_error_code() == Some(sql::ErrorCode::ConstraintViolation) {
            return DUPLICATE;
        }
        eprintln!("SQLite: {err}");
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
pub use channels::{Channel, Edit};
use channels::{by_id, by_name};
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

pub struct Db {
    connection: Connection,
    limits: std::sync::Arc<crate::runtime::Limiter<(String, bool)>>,
}

fn message(row: &sql::Row) -> sql::Result<Message> {
    let mut msg = Message {
        id: row.get("id")?,
        channel_id: row.get("channel_id")?,
        channel: row.get("channel")?,
        kind: row.get("kind")?,
        body: Body {
            title: row.get("title")?,
            content: row.get("content")?,
            description: row.get("description")?,
            render_mode: row.get("render_mode")?,
            url: row.get("url")?,
            to: row.get("recipient")?,
        },
        uuid: row.get("batch")?,
        share_url: row.get("link")?,
        created_at: row.get("created_at")?,
        status: if row.get::<_, bool>("queued")? {
            "queued".into()
        } else {
            row.get("status")?
        },
        error: row.get("error")?,
        failure_kind: row.get("failure_kind")?,
        retry_uuid: row.get("retry_uuid")?,
        retry_of: row.get("retry_of")?,
        completed_at: row.get("completed_at")?,
        duration_ms: row.get("duration_ms")?,
        share_expires_at: row.get("share_expires_at")?,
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

fn now() -> i64 {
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
    pub async fn open(path: std::path::PathBuf) -> tokio_rusqlite::Result<Self> {
        let db = Connection::open(path).await?;
        db.call(|db| {
            db.execute_batch(include_str!("schema.sql"))?;
            let tx = db.transaction()?;
            let version = tx.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?;
            if !(0..=5).contains(&version) {
                return Err(sql::Error::InvalidQuery);
            }
            if version == 0 {
                tx.execute_batch(include_str!("store/expand.sql"))?;
            }
            if version < 2 {
                tx.execute_batch(include_str!("store/outcomes.sql"))?;
            }
            if version < 3 {
                tx.execute_batch(include_str!("store/routing.sql"))?;
                hooks::preserve_literal_fields(&tx)?;
            }
            if version < 4 {
                tx.execute_batch(include_str!("store/templates.sql"))?;
                tx.execute_batch(include_str!("store/access.sql"))?;
            }
            if version < 5 {
                tx.execute_batch(include_str!("store/operations.sql"))?;
            }
            // Only never-claimed queue items are safe to resume.
            tx.execute(
                "UPDATE messages SET status='failed',failure_kind='unknown',completed_at=unixepoch(),error='服务重启，投递结果未知'
                 WHERE status='pending' AND queued=0",
                [],
            )?;
            tx.commit()
        })
        .await?;
        Ok(Self {
            connection: db,
            limits: Default::default(),
        })
    }

    // One worker serializes writes without blocking Tokio while SQLite is busy.
    pub async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut sql::Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.connection
            .call_raw(f)
            .await
            .map_err(|_| internal("数据库连接已关闭"))?
    }

    pub async fn stats(&self, edges: Vec<i64>) -> Result<Vec<Counts>> {
        self.run(move |db| {
            let mut stmt = db.prepare(
                "SELECT count(*), count(*) FILTER(WHERE status='success'),
                 count(*) FILTER(WHERE status='failed')
                 FROM messages WHERE created_at>=? AND created_at<?",
            )?;
            let mut days = Vec::with_capacity(edges.len());
            for bounds in edges.windows(2) {
                days.push(stmt.query_row([bounds[0], bounds[1]], |r| {
                    Ok(Counts {
                        total: r.get(0)?,
                        success: r.get(1)?,
                        failed: r.get(2)?,
                    })
                })?);
            }
            Ok(days)
        })
        .await
    }
}

impl Db {
    pub async fn detail(&self, id: i64) -> Result<Message> {
        self.run(move |db| {
            let mut m = db
                .query_row("SELECT * FROM messages WHERE id=?", [id], message)
                .optional()?
                .ok_or(NO_MESSAGE)?;
            attach_share(&mut m, &settings::read_settings(db)?);
            Ok(m)
        })
        .await
    }
    pub async fn shared(&self, link: String) -> Result<Message> {
        self.run(move |db| {
            if !settings::read_settings(db)?.share || link.len() != 64 {
                return Err(NO_MESSAGE);
            }
            db.query_row("SELECT * FROM messages WHERE link=? AND (share_expires_at IS NULL OR share_expires_at>unixepoch())", [link], message)
                .optional()?
                .ok_or(NO_MESSAGE)
        })
        .await
    }

    pub async fn share(&self, id: i64, hours: Option<u32>) -> Result<Message> {
        if hours.is_some_and(|hours| hours > 87600) {
            return Err(invalid("分享有效期最多 87600 小时，0 表示长期有效"));
        }
        self.run(move |db| {
            let tx = db.transaction()?;
            let cfg = settings::read_settings(&tx)?;
            if hours.is_some() && (!cfg.persist || !cfg.share) {
                return Err(invalid("请先启用消息记录与分享"));
            }
            // claim() reads the current link. A replacement made before claim
            // would get sent to the remote destination instead of the original.
            if hours.is_some()
                && tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM messages WHERE id=? AND queued=1)",
                    [id],
                    |row| row.get::<_, bool>(0),
                )?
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
            if tx.execute(
                "UPDATE messages SET link=?,share_expires_at=? WHERE id=?",
                params![key, expires, id],
            )? == 0
            {
                return Err(NO_MESSAGE);
            }
            let mut m = tx.query_row("SELECT * FROM messages WHERE id=?", [id], message)?;
            attach_share(&mut m, &cfg);
            tx.commit()?;
            Ok(m)
        })
        .await
    }

    pub async fn delete_messages(&self, id: Option<i64>, days: u32) -> Result<usize> {
        self.run(move |db| {
            Ok(db.execute(
                "DELETE FROM messages WHERE status!='pending' AND (?1 IS NULL OR id=?1)
                AND (?2=0 OR created_at<unixepoch()-?2*86400)",
                params![id, days],
            )?)
        })
        .await
    }
}
