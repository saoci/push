use super::*;
use crate::auth;

const MISSING_TOKEN: Error = Error(StatusCode::NOT_FOUND, "令牌不存在");

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub name: String,
    #[serde(deserialize_with = "Option::<i64>::deserialize")]
    pub channel_id: Option<i64>,
    pub enabled: bool,
    pub can_send: bool,
    pub can_status: bool,
    pub can_retry: bool,
    #[serde(deserialize_with = "Option::<i64>::deserialize")]
    pub expires_at: Option<i64>,
    pub rpm: u32,
}

#[derive(Serialize)]
pub struct Token {
    id: i64,
    #[serde(flatten)]
    policy: Policy,
    created_at: i64,
    last_used_at: Option<i64>,
    rotated_at: Option<i64>,
    expired: bool,
}

fn policy(r: &sql::Row) -> sql::Result<Policy> {
    Ok(Policy {
        name: r.get("name")?,
        channel_id: r.get("channel_id")?,
        enabled: r.get("enabled")?,
        can_send: r.get("can_send")?,
        can_status: r.get("can_status")?,
        can_retry: r.get("can_retry")?,
        expires_at: r.get("expires_at")?,
        rpm: r.get("rpm")?,
    })
}

pub fn active(db: &sql::Connection, hash: &str) -> Result<Policy> {
    db.query_row(
        "SELECT t.* FROM named_tokens t LEFT JOIN channels c ON t.channel_id=c.id
         WHERE t.hash=? AND t.enabled=1 AND (t.expires_at IS NULL OR t.expires_at>unixepoch())
         AND (t.channel_id IS NULL OR c.enabled=1)",
        [hash],
        policy,
    )
    .optional()?
    .ok_or(auth::DENIED)
}

impl Policy {
    fn validate(&mut self, db: &sql::Connection, id: Option<i64>) -> Result<()> {
        self.name = self.name.trim().to_owned();
        if !(1..=48).contains(&self.name.chars().count()) || self.name.chars().any(char::is_control)
        {
            return Err(invalid("令牌名称需为 1 至 48 个字符"));
        }
        if !(self.can_send || self.can_status || self.can_retry) {
            return Err(invalid("请至少选择一项权限"));
        }
        if !(1..=60000).contains(&self.rpm) {
            return Err(invalid("令牌每分钟请求上限需为 1 至 60000"));
        }
        if let Some(expiry) = self.expires_at {
            let now: i64 = db.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
            if expiry <= now || expiry > 253402300799 {
                return Err(invalid("有效期必须晚于当前时间"));
            }
        }
        if let Some(channel) = self.channel_id {
            by_id(db, channel)?;
        }
        if let Some(id) = id {
            let previous: Option<i64> = db
                .query_row(
                    "SELECT channel_id FROM named_tokens WHERE id=?",
                    [id],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or(MISSING_TOKEN)?;
            if previous != self.channel_id {
                return Err(invalid("令牌绑定的通道不能更改，请新建令牌"));
            }
        }
        let duplicate: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM named_tokens WHERE name=? AND id!=?)",
            params![self.name, id.unwrap_or(-1)],
            |r| r.get(0),
        )?;
        if duplicate {
            return Err(Error(StatusCode::CONFLICT, "令牌名称已存在"));
        }
        Ok(())
    }
}

fn issue_key() -> Result<String> {
    Ok(format!("key_{}", auth::random_key()?))
}

impl Db {
    pub async fn named_tokens(&self) -> Result<Vec<Token>> {
        self.run(|db| {
            let mut stmt = db.prepare(
                "SELECT *,expires_at IS NOT NULL AND expires_at<=unixepoch() AS expired
                 FROM named_tokens ORDER BY id DESC",
            )?;
            let tokens = stmt
                .query_map([], |r| {
                    Ok(Token {
                        id: r.get("id")?,
                        policy: policy(r)?,
                        created_at: r.get("created_at")?,
                        last_used_at: r.get("last_used_at")?,
                        rotated_at: r.get("rotated_at")?,
                        expired: r.get("expired")?,
                    })
                })?
                .collect::<sql::Result<_>>()?;
            Ok(tokens)
        })
        .await
    }

    pub async fn create_token(&self, mut p: Policy) -> Result<(i64, String)> {
        self.run(move |db| {
            p.validate(db, None)?;
            let value = issue_key()?;
            db.execute(
                "INSERT INTO named_tokens(name,hash,channel_id,enabled,can_send,can_status,can_retry,expires_at,rpm)
                 VALUES(?,?,?,?,?,?,?,?,?)",
                params![p.name, auth::digest(&value), p.channel_id, p.enabled, p.can_send, p.can_status, p.can_retry, p.expires_at, p.rpm],
            )?;
            Ok((db.last_insert_rowid(), value))
        }).await
    }

    pub async fn edit_token(&self, id: i64, mut p: Policy) -> Result<()> {
        self.run(move |db| {
            p.validate(db, Some(id))?;
            db.execute(
                "UPDATE named_tokens SET name=?,enabled=?,can_send=?,can_status=?,can_retry=?,expires_at=?,rpm=? WHERE id=?",
                params![p.name, p.enabled, p.can_send, p.can_status, p.can_retry, p.expires_at, p.rpm, id],
            )?;
            Ok(())
        }).await
    }

    pub async fn rotate_token(&self, id: i64) -> Result<String> {
        self.run(move |db| {
            let value = issue_key()?;
            if db.execute(
                "UPDATE named_tokens SET hash=?,rotated_at=unixepoch(),last_used_at=NULL WHERE id=?",
                params![auth::digest(&value), id],
            )? == 0 {
                return Err(MISSING_TOKEN);
            }
            Ok(value)
        }).await
    }

    pub async fn revoke_token(&self, id: i64) -> Result<()> {
        self.run(move |db| {
            if db.execute("DELETE FROM named_tokens WHERE id=?", [id])? == 0 {
                return Err(MISSING_TOKEN);
            }
            Ok(())
        })
        .await
    }
}
