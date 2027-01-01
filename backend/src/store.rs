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

#[derive(Clone, Serialize)]
pub struct Channel {
    pub id: i64,
    pub name: String,
    pub kind: String,
    #[serde(skip)]
    pub secret: String,
    #[serde(skip)]
    pub target: String,
    pub enabled: bool,
    pub is_default: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub secret: String,
    #[serde(default)]
    pub target: String,
    pub enabled: bool,
}

#[derive(Clone, Serialize)]
pub struct Message {
    pub id: i64,
    pub channel_id: i64,
    pub channel: String,
    pub kind: String,
    pub title: String,
    pub content: String,
    pub created_at: i64,
    pub status: String,
    pub error: Option<String>,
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

fn channel(row: &sql::Row) -> sql::Result<Channel> {
    Ok(Channel {
        id: row.get("id")?,
        name: row.get("name")?,
        kind: row.get("kind")?,
        secret: row.get("secret")?,
        target: row.get("target")?,
        enabled: row.get("enabled")?,
        is_default: row.get("is_default")?,
    })
}

fn message(row: &sql::Row) -> sql::Result<Message> {
    Ok(Message {
        id: row.get("id")?,
        channel_id: row.get("channel_id")?,
        channel: row.get("channel")?,
        kind: row.get("kind")?,
        title: row.get("title")?,
        content: row.get("content")?,
        created_at: row.get("created_at")?,
        status: row.get("status")?,
        error: row.get("error")?,
    })
}

fn by_id(db: &sql::Connection, id: i64) -> Result<Channel> {
    db.query_row("SELECT * FROM channels WHERE id=?", [id], channel)
        .optional()?
        .ok_or(MISSING)
}

impl Db {
    pub async fn open(path: std::path::PathBuf) -> tokio_rusqlite::Result<Self> {
        let db = Connection::open(path).await?;
        db.call(|db| db.execute_batch(include_str!("schema.sql")))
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

    pub async fn channels(&self) -> Result<Vec<Channel>> {
        self.run(|db| {
            let mut stmt = db.prepare("SELECT * FROM channels ORDER BY id")?;
            Ok(stmt.query_map([], channel)?.collect::<sql::Result<_>>()?)
        })
        .await
    }

    pub async fn save(&self, id: Option<i64>, mut edit: Edit, local: bool) -> Result<Channel> {
        self.run(move |db| {
            edit.name = edit.name.trim().to_owned();
            if edit.name.is_empty()
                || edit.name.chars().count() > 48
                || edit.name.contains([',', '，'])
                || edit.name.chars().any(char::is_control)
            {
                return Err(invalid(
                    "请输入 1 至 48 个字符的通道名，不可包含逗号或控制字符",
                ));
            }
            if let Some(id) = id {
                let old = by_id(db, id)?;
                if old.kind == "inbox" || old.kind != edit.kind {
                    return Err(invalid("不能修改内置通道或变更类型"));
                }
                if old.is_default && !edit.enabled {
                    return Err(invalid("请先设置其他默认通道"));
                }
                if edit.secret.is_empty() {
                    edit.secret = old.secret;
                }
                if edit.target.is_empty() {
                    edit.target = old.target;
                }
            }
            crate::delivery::validate(&edit, local)?;
            let saved_id = match id {
                Some(id) => {
                    db.execute(
                        "UPDATE channels SET name=?,secret=?,target=?,enabled=? WHERE id=?",
                        params![edit.name, edit.secret, edit.target, edit.enabled, id],
                    )?;
                    id
                }
                None => {
                    db.execute(
                        "INSERT INTO channels(name,kind,secret,target,enabled) VALUES(?,?,?,?,?)",
                        params![edit.name, edit.kind, edit.secret, edit.target, edit.enabled],
                    )?;
                    db.last_insert_rowid()
                }
            };
            by_id(db, saved_id)
        })
        .await
    }

    pub async fn set_default(&self, id: i64) -> Result<()> {
        self.run(move |db| {
            if !by_id(db, id)?.enabled {
                return Err(invalid("请先启用此通道"));
            }
            let tx = db.transaction()?;
            tx.execute("UPDATE channels SET is_default=0 WHERE is_default=1", [])?;
            tx.execute("UPDATE channels SET is_default=1 WHERE id=?", [id])?;
            Ok(tx.commit()?)
        })
        .await
    }

    pub async fn delete(&self, id: i64) -> Result<()> {
        self.run(move |db| {
            let old = by_id(db, id)?;
            if old.kind == "inbox" || old.is_default {
                return Err(invalid("不能删除内置通道或默认通道"));
            }
            db.execute("DELETE FROM channels WHERE id=?", [id])?;
            Ok(())
        })
        .await
    }

    pub async fn reserve(
        &self,
        names: Vec<String>,
        title: String,
        content: String,
    ) -> Result<Vec<(i64, Channel)>> {
        self.run(move |db| {
            // Validate every destination before committing any delivery.
            let tx = db.transaction()?;
            let channels = if names.is_empty() {
                vec![tx.query_row("SELECT * FROM channels WHERE is_default=1", [], channel)?]
            } else {
                names
                    .into_iter()
                    .map(|name| {
                        tx.query_row("SELECT * FROM channels WHERE name=?", [name], channel)
                            .optional()?
                            .ok_or(MISSING)
                    })
                    .collect::<Result<Vec<_>>>()?
            };
            let mut pending = Vec::new();
            for ch in channels {
                if !ch.enabled {
                    return Err(invalid("所选通道已停用"));
                }
                tx.execute(
                    "INSERT INTO messages(channel_id,channel,kind,title,content) VALUES(?,?,?,?,?)",
                    params![ch.id, ch.name, ch.kind, title, content],
                )?;
                pending.push((tx.last_insert_rowid(), ch));
            }
            tx.commit()?;
            Ok(pending)
        })
        .await
    }

    pub async fn finish(&self, id: i64, error: Option<String>) -> Result<Message> {
        self.run(move |db| {
            let status = if error.is_some() { "failed" } else { "success" };
            Ok(db.query_row(
                "UPDATE messages SET status=?,error=? WHERE id=? RETURNING *",
                params![status, error, id],
                message,
            )?)
        })
        .await
    }

    pub async fn history(&self, filter: Filter) -> Result<History> {
        self.run(move |db| {
            let limit = if filter.limit == 0 { 20 } else { filter.limit.min(100) };
            let offset = i64::from(filter.page.saturating_sub(1)) * i64::from(limit);
            let cond = "FROM messages WHERE (?1='' OR status=?1)
                        AND (?2='' OR instr(title,?2)>0 OR instr(content,?2)>0 OR instr(channel,?2)>0)";
            let total = db.query_row(
                &format!("SELECT count(*) {cond}"),
                params![filter.status, filter.q],
                |r| r.get(0),
            )?;
            let sql = format!("SELECT * {cond} ORDER BY id DESC LIMIT ?3 OFFSET ?4");
            let mut stmt = db.prepare(&sql)?;
            let items = stmt
                .query_map(params![filter.status, filter.q, limit, offset], message)?
                .collect::<sql::Result<_>>()?;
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
