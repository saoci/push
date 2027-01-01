pub mod hooks;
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

mod channels;
mod dispatch;
use crate::input::Body;
pub use dispatch::Job;
const NO_MESSAGE: Error = Error(StatusCode::NOT_FOUND, "消息不存在");
mod settings;
pub use channels::{Channel, Edit};
use channels::{by_id, by_name};
pub use settings::{GithubBinding, LoginMethods, Settings};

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
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Filter {
    pub status: String,
    pub q: String,
    pub page: u32,
    pub limit: u32,
}

#[derive(Serialize)]
pub struct History {
    pub total: i64,
    pub items: Vec<Message>,
}

#[derive(Serialize, Default, Clone)]
pub struct Counts {
    pub total: i64,
    pub success: i64,
    pub failed: i64,
}

pub struct Db(Connection);

fn message(row: &sql::Row) -> sql::Result<Message> {
    Ok(Message {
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
    })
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
        .filter(|_| cfg.share)
        .map(|key| format!("{}/message/{key}", cfg.base_url));
}

impl Db {
    pub async fn open(path: std::path::PathBuf) -> tokio_rusqlite::Result<Self> {
        let db = Connection::open(path).await?;
        db.call(|db| {
            db.execute_batch(include_str!("schema.sql"))?;
            let tx = db.transaction()?;
            let version = tx.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?;
            if !(0..=2).contains(&version) {
                return Err(sql::Error::InvalidQuery);
            }
            if version == 0 {
                tx.execute_batch(include_str!("store/expand.sql"))?;
            }
            if version < 2 {
                tx.execute_batch(include_str!("store/outcomes.sql"))?;
            }
            // Only never-claimed queue items are safe to resume.
            tx.execute(
                "UPDATE messages SET status='failed',failure_kind='unknown',error='服务重启，投递结果未知'
                 WHERE status='pending' AND queued=0",
                [],
            )?;
            tx.commit()
        })
        .await?;
        Ok(Self(db))
    }

    // One worker serializes writes without blocking Tokio while SQLite is busy.
    pub async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut sql::Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.0
            .call_raw(f)
            .await
            .map_err(|_| internal("数据库连接已关闭"))?
    }

    pub async fn history(&self, filter: Filter) -> Result<History> {
        self.run(move |db| {
            let limit = if filter.limit == 0 {
                20
            } else {
                filter.limit.min(100)
            };
            let offset = i64::from(filter.page.saturating_sub(1)) * i64::from(limit);
            let cond = "FROM messages
                WHERE (?1='' OR (queued=1 AND ?1='queued') OR (queued=0 AND status=?1)
                       OR failure_kind=?1)
                AND (?2='' OR instr(title,?2)>0 OR instr(content,?2)>0 OR instr(channel,?2)>0
                    OR instr(description,?2)>0 OR batch=?2 OR CAST(id AS TEXT)=?2)";
            let total = db.query_row(
                &format!("SELECT count(*) {cond}"),
                params![filter.status, filter.q],
                |r| r.get(0),
            )?;
            let sql = format!("SELECT * {cond} ORDER BY id DESC LIMIT ?3 OFFSET ?4");
            let mut stmt = db.prepare(&sql)?;
            let mut items = stmt
                .query_map(params![filter.status, filter.q, limit, offset], message)?
                .collect::<sql::Result<_>>()?;
            let cfg = settings::read_settings(db)?;
            for item in &mut items {
                attach_share(item, &cfg);
            }
            Ok(History { total, items })
        })
        .await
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
            db.query_row("SELECT * FROM messages WHERE link=?", [link], message)
                .optional()?
                .ok_or(NO_MESSAGE)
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
