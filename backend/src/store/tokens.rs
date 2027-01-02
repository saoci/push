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

fn policy(r: &Row) -> Result<Policy> {
    Ok(Policy {
        name: r.try_get("name")?,
        channel_id: r.try_get("channel_id")?,
        enabled: r.try_get("enabled")?,
        can_send: r.try_get("can_send")?,
        can_status: r.try_get("can_status")?,
        can_retry: r.try_get("can_retry")?,
        expires_at: r.try_get("expires_at")?,
        rpm: u32::try_from(r.try_get::<_, i64>("rpm")?)
            .map_err(|_| internal("无法读取令牌频率上限"))?,
    })
}

pub async fn active(db: &Transaction<'_>, hash: &str) -> Result<Policy> {
    let row = db
        .query_opt(
            "SELECT t.* FROM named_tokens t LEFT JOIN channels c ON t.channel_id=c.id
         WHERE t.hash=$1 AND t.enabled AND (t.expires_at IS NULL OR t.expires_at>$2)
         AND (t.channel_id IS NULL OR c.enabled)",
            &[&hash, &now()],
        )
        .await?
        .ok_or(auth::DENIED)?;
    policy(&row)
}

impl Policy {
    async fn validate(&mut self, db: &Transaction<'_>, id: Option<i64>) -> Result<()> {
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
        if self
            .expires_at
            .is_some_and(|expiry| expiry <= now() || expiry > 253402300799)
        {
            return Err(invalid("有效期必须晚于当前时间"));
        }
        if let Some(channel) = self.channel_id {
            by_id(db, channel).await?;
        }
        if let Some(id) = id {
            let previous: Option<i64> = db
                .query_opt("SELECT channel_id FROM named_tokens WHERE id=$1", &[&id])
                .await?
                .ok_or(MISSING_TOKEN)?
                .try_get(0)?;
            if previous != self.channel_id {
                return Err(invalid("令牌绑定的通道不能更改，请新建令牌"));
            }
        }
        let duplicate: bool = db.query_one(
            "SELECT EXISTS(SELECT 1 FROM named_tokens WHERE lower(name)=lower($1) AND id IS DISTINCT FROM $2)",
            &[&self.name, &id],
        ).await?.try_get(0)?;
        if duplicate {
            return Err(Error(StatusCode::CONFLICT, "令牌名称已存在"));
        }
        Ok(())
    }
}

fn issue_key() -> Result<String> {
    Ok(format!("key_{}", auth::random_key()?))
}

pub async fn verify_push_token(db: &Transaction<'_>, hash: &str) -> Result<()> {
    db.query_opt("SELECT 1 FROM push_token WHERE hash=$1", &[&hash])
        .await?
        .ok_or(auth::DENIED)?;
    Ok(())
}

pub async fn channel_for_token(db: &Transaction<'_>, hash: &str) -> Result<i64> {
    Ok(db
        .query_opt(
            "SELECT id FROM channels WHERE token_hash=$1 AND enabled",
            &[&hash],
        )
        .await?
        .ok_or(auth::DENIED)?
        .try_get(0)?)
}

pub async fn mark_used(db: &Transaction<'_>, hash: &str) -> Result<()> {
    db.execute(
        "UPDATE named_tokens SET last_used_at=$2 WHERE hash=$1 AND last_used_at IS DISTINCT FROM $2",
        &[&hash, &now()],
    ).await?;
    Ok(())
}

impl Db {
    pub async fn has_push_token(&self) -> Result<bool> {
        self.read(async |db| {
            Ok(db
                .query_one("SELECT EXISTS(SELECT 1 FROM push_token)", &[])
                .await?
                .try_get(0)?)
        })
        .await
    }

    pub async fn set_push_token(&self, hash: Option<String>) -> Result<()> {
        self.run(async move |db| {
            if let Some(hash) = hash {
                db.execute(
                    "INSERT INTO push_token(id,hash) VALUES(1,$1)
                     ON CONFLICT (id) DO UPDATE SET hash=excluded.hash",
                    &[&hash],
                )
                .await?;
            } else {
                db.execute("DELETE FROM push_token", &[]).await?;
            }
            Ok(())
        })
        .await
    }

    pub async fn named_tokens(&self) -> Result<Vec<Token>> {
        self.read(async |db| {
            db.query(
                "SELECT *,expires_at IS NOT NULL AND expires_at<=$1 AS expired
                 FROM named_tokens ORDER BY id DESC",
                &[&now()],
            )
            .await?
            .iter()
            .map(|r| {
                Ok(Token {
                    id: r.try_get("id")?,
                    policy: policy(r)?,
                    created_at: r.try_get("created_at")?,
                    last_used_at: r.try_get("last_used_at")?,
                    rotated_at: r.try_get("rotated_at")?,
                    expired: r.try_get("expired")?,
                })
            })
            .collect()
        })
        .await
    }

    pub async fn create_token(&self, mut p: Policy) -> Result<(i64, String)> {
        self.run(async move |db| {
            p.validate(db, None).await?;
            let value = issue_key()?;
            let row = db.query_one(
                "INSERT INTO named_tokens(name,hash,channel_id,enabled,can_send,can_status,can_retry,expires_at,rpm)
                 VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9) RETURNING id",
                &[&p.name, &auth::digest(&value), &p.channel_id, &p.enabled, &p.can_send, &p.can_status, &p.can_retry, &p.expires_at, &i64::from(p.rpm)],
            ).await?;
            Ok((row.try_get(0)?, value))
        }).await
    }

    pub async fn edit_token(&self, id: i64, mut p: Policy) -> Result<()> {
        self.run(async move |db| {
            p.validate(db, Some(id)).await?;
            db.execute(
                "UPDATE named_tokens SET name=$1,enabled=$2,can_send=$3,can_status=$4,can_retry=$5,expires_at=$6,rpm=$7 WHERE id=$8",
                &[&p.name, &p.enabled, &p.can_send, &p.can_status, &p.can_retry, &p.expires_at, &i64::from(p.rpm), &id],
            ).await?;
            Ok(())
        }).await
    }

    pub async fn rotate_token(&self, id: i64) -> Result<String> {
        self.run(async move |db| {
            let value = issue_key()?;
            if db
                .execute(
                    "UPDATE named_tokens SET hash=$1,rotated_at=$2,last_used_at=NULL WHERE id=$3",
                    &[&auth::digest(&value), &now(), &id],
                )
                .await?
                == 0
            {
                return Err(MISSING_TOKEN);
            }
            Ok(value)
        })
        .await
    }

    pub async fn revoke_token(&self, id: i64) -> Result<()> {
        self.run(async move |db| {
            if db
                .execute("DELETE FROM named_tokens WHERE id=$1", &[&id])
                .await?
                == 0
            {
                return Err(MISSING_TOKEN);
            }
            Ok(())
        })
        .await
    }
}
