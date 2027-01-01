use super::*;
use crate::delivery::outbound::Http;
use serde_json::Value;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub server: String,
    pub port: u16,
    pub tls: String,
    pub username: String,
    pub from: String,
    pub app_id: String,
    pub agent_id: String,
    pub template_id: String,
    pub region: String,
    pub client: String,
    pub template: Option<Value>,
    pub receipt: Option<crate::delivery::Receipt>,
    pub http: Option<Http>,
}

// Config is serialized in full for storage and encrypted export only.
fn public_config<S: serde::Serializer>(
    config: &Config,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    if config.http.is_none() {
        return config.serialize(serializer);
    }
    let mut public = config.clone();
    if let Some(http) = &mut public.http {
        http.redact();
    }
    public.serialize(serializer)
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Member {
    pub id: i64,
    #[serde(default)]
    pub to: String,
}

#[derive(Clone, Default, Serialize)]
pub struct Channel {
    pub id: i64,
    pub name: String,
    pub kind: String,
    #[serde(skip)]
    pub secret: String,
    #[serde(skip)]
    pub target: String,
    #[serde(skip)]
    pub signing_key: String,
    pub signed: bool,
    pub has_token: bool,
    pub enabled: bool,
    pub is_default: bool,
    pub note: String,
    pub created_at: Option<i64>,
    #[serde(serialize_with = "public_config")]
    pub config: Config,
    pub members: Vec<Member>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub secret: String,
    #[serde(default)]
    pub clear_secret: bool,
    #[serde(default)]
    pub target: String,
    pub signing_key: Option<String>,
    pub enabled: bool,
    pub note: Option<String>,
    pub config: Option<Config>,
    pub members: Option<Vec<Member>>,
}

fn read_channel(row: &sql::Row) -> sql::Result<Channel> {
    let signing_key: String = row.get("signing_key")?;
    Ok(Channel {
        id: row.get("id")?,
        name: row.get("name")?,
        kind: row.get("kind")?,
        secret: row.get("secret")?,
        target: row.get("target")?,
        signed: !signing_key.is_empty(),
        signing_key,
        has_token: row.get::<_, Option<String>>("token_hash")?.is_some(),
        enabled: row.get("enabled")?,
        is_default: row.get("is_default")?,
        note: row.get("note")?,
        created_at: row.get("created_at")?,
        config: serde_json::from_str(&row.get::<_, String>("config")?).map_err(|e| {
            sql::Error::FromSqlConversionFailure(0, sql::types::Type::Text, Box::new(e))
        })?,
        members: Vec::new(),
    })
}

fn with_members(db: &sql::Connection, mut ch: Channel) -> Result<Channel> {
    if ch.kind == "group" {
        let mut stmt = db.prepare_cached(
            "SELECT member_id,recipient FROM members WHERE owner_id=? ORDER BY position",
        )?;
        ch.members = stmt
            .query_map([ch.id], |r| {
                Ok(Member {
                    id: r.get(0)?,
                    to: r.get(1)?,
                })
            })?
            .collect::<sql::Result<_>>()?;
    }
    Ok(ch)
}

pub(super) fn by_id(db: &sql::Connection, id: i64) -> Result<Channel> {
    let ch = db
        .query_row("SELECT * FROM channels WHERE id=?", [id], read_channel)
        .optional()?
        .ok_or(MISSING)?;
    with_members(db, ch)
}

pub(super) fn by_name(db: &sql::Connection, name: &str) -> Result<Channel> {
    let ch = db
        .query_row("SELECT * FROM channels WHERE name=?", [name], read_channel)
        .optional()?
        .ok_or(MISSING)?;
    with_members(db, ch)
}

pub(super) fn check_default_storage(db: &sql::Connection, ch: &Channel) -> Result<()> {
    let mut uses_inbox = ch.kind == "inbox";
    for member in &ch.members {
        uses_inbox |= by_id(db, member.id)?.kind == "inbox";
    }
    if uses_inbox {
        return Err(invalid(
            "本地收件箱需要保存记录，请先设置不含收件箱的外部默认通道",
        ));
    }
    Ok(())
}

impl Edit {
    pub(super) fn merge(self, old: Channel) -> Result<Channel> {
        let name = self.name.trim();
        if name.is_empty()
            || name.chars().count() > 48
            || name.contains([',', '，'])
            || name.chars().any(char::is_control)
        {
            return Err(invalid(
                "请输入 1 至 48 个字符的通道名，不可包含逗号或控制字符",
            ));
        }
        let note = self.note.unwrap_or(old.note).trim().to_string();
        if note.chars().count() > 180 {
            return Err(invalid("备注最多 180 个字符"));
        }
        let moved = !self.secret.is_empty() && self.secret != old.secret;
        let mut previous = old.config;
        let http = previous.http.take();
        let mut config = self.config.unwrap_or(previous);
        config.http = Http::merge(config.http, http, moved)?;
        let secret = if self.clear_secret {
            if !matches!(self.kind.as_str(), "smtp" | "onebot") || !self.secret.is_empty() {
                return Err(invalid("只能清除 SMTP 或 OneBot 的可选凭证"));
            }
            String::new()
        } else if self.secret.is_empty() {
            old.secret
        } else {
            self.secret
        };
        Ok(Channel {
            name: name.to_owned(),
            kind: self.kind,
            secret,
            target: if self.target.is_empty() {
                old.target
            } else {
                self.target
            },
            signing_key: self.signing_key.unwrap_or(old.signing_key),
            config,
            members: self.members.unwrap_or(old.members),
            enabled: self.enabled,
            is_default: old.is_default,
            note,
            ..Default::default()
        })
    }
}

pub(super) fn validate_members(db: &sql::Connection, ch: &Channel) -> Result<()> {
    if ch.kind != "group" {
        if !ch.members.is_empty() {
            return Err(invalid("仅通道群组支持成员"));
        }
        return Ok(());
    }
    if !(1..=16).contains(&ch.members.len()) {
        return Err(invalid("群组需包含 1 至 16 个投递目标"));
    }
    let mut recipients = crate::delivery::Recipients::default();
    for m in &ch.members {
        let member = by_id(db, m.id)?;
        if member.kind == "group" || !recipients.insert(&member, &m.to)? {
            return Err(invalid(
                "群组不能嵌套或包含相同的投递目标。自定义 Webhook 需在模板中使用 $to 才能区分接收人",
            ));
        }
        if ch.is_default && !member.enabled {
            return Err(invalid("默认群组中的所有成员都必须启用"));
        }
    }
    Ok(())
}

fn editable(db: &sql::Connection, id: i64, edit: &Edit) -> Result<Channel> {
    let old = by_id(db, id)?;
    if old.kind == "inbox" || old.kind != edit.kind {
        return Err(invalid("不能修改内置通道或变更类型"));
    }
    if !edit.enabled {
        let required: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM members JOIN channels ON channels.id=owner_id
             WHERE member_id=? AND is_default=1)",
            [id],
            |r| r.get(0),
        )?;
        if old.is_default || required {
            return Err(invalid("请先设置其他默认通道"));
        }
    }
    if in_queue(db, id)? {
        return Err(invalid("该通道有排队任务，请稍后修改"));
    }
    Ok(old)
}

pub(super) fn write_channel(tx: &sql::Transaction, id: Option<i64>, ch: &Channel) -> Result<i64> {
    let config = serde_json::to_string(&ch.config).map_err(|_| invalid("配置格式错误"))?;
    let saved = if let Some(id) = id {
        tx.execute(
            "UPDATE channels SET name=?,secret=?,target=?,enabled=?,note=?,signing_key=?,
             config=?,revision=revision+1 WHERE id=?",
            params![
                ch.name,
                ch.secret,
                ch.target,
                ch.enabled,
                ch.note,
                ch.signing_key,
                config,
                id
            ],
        )?;
        tx.execute("DELETE FROM members WHERE owner_id=?", [id])?;
        id
    } else {
        tx.execute(
            "INSERT INTO channels(name,kind,secret,target,enabled,note,signing_key,config,created_at)
             VALUES(?,?,?,?,?,?,?,?,unixepoch())",
            params![ch.name,ch.kind,ch.secret,ch.target,ch.enabled,ch.note,ch.signing_key,config]
        )?;
        tx.last_insert_rowid()
    };
    for (pos, m) in ch.members.iter().enumerate() {
        tx.execute(
            "INSERT INTO members(owner_id,member_id,recipient,position) VALUES(?,?,?,?)",
            params![saved, m.id, m.to, pos as i64],
        )?;
    }
    Ok(saved)
}

pub(super) fn save_channel(
    tx: &sql::Transaction,
    id: Option<i64>,
    edit: Edit,
    local: bool,
) -> Result<Channel> {
    let old = match id {
        Some(id) => editable(tx, id, &edit)?,
        None => Channel::default(),
    };
    let ch = edit.merge(old)?;
    validate_members(tx, &ch)?;
    if ch.is_default && !settings::read_settings(tx)?.persist {
        check_default_storage(tx, &ch)?;
    }
    crate::delivery::validate(&ch, local)?;
    let saved = write_channel(tx, id, &ch)?;
    if id.is_some() && ch.kind != "group" {
        // A change to the default recipient or $to template can merge two
        // previously distinct members. Roll back the entire edit on conflict.
        let mut owners = tx.prepare("SELECT DISTINCT owner_id FROM members WHERE member_id=?")?;
        for owner in owners.query_map([saved], |row| row.get(0))? {
            validate_members(tx, &by_id(tx, owner?)?)?;
        }
    }
    by_id(tx, saved)
}

impl Db {
    pub async fn channels(&self) -> Result<Vec<Channel>> {
        self.run(|db| {
            let mut stmt = db.prepare("SELECT * FROM channels ORDER BY id")?;
            stmt.query_map([], read_channel)?
                .map(|ch| with_members(db, ch?))
                .collect()
        })
        .await
    }

    pub async fn save(&self, id: Option<i64>, edit: Edit, local: bool) -> Result<Channel> {
        self.run(move |db| {
            let tx = db.transaction()?;
            let result = save_channel(&tx, id, edit, local)?;
            tx.commit()?;
            Ok(result)
        })
        .await
    }

    pub async fn set_default(&self, id: i64) -> Result<()> {
        self.run(move |db| {
            let tx = db.transaction()?;
            let ch = by_id(&tx, id)?;
            if !ch.enabled
                || ch
                    .members
                    .iter()
                    .any(|m| !by_id(&tx, m.id).is_ok_and(|c| c.enabled))
            {
                return Err(invalid("请先启用通道与所有成员"));
            }
            if !settings::read_settings(&tx)?.persist {
                check_default_storage(&tx, &ch)?;
            }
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
            if in_queue(db, id)? {
                return Err(invalid("该通道有排队任务，请稍后删除"));
            }
            let referenced: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM members WHERE member_id=?1
                 UNION ALL SELECT 1 FROM hooks WHERE channel_id=?1)",
                [id],
                |r| r.get(0),
            )?;
            if referenced {
                return Err(invalid("请先解除群组或 Webhook 对该通道的引用"));
            }
            db.execute("DELETE FROM channels WHERE id=?", [id])?;
            Ok(())
        })
        .await
    }

    pub async fn token(&self, id: i64, hash: Option<String>) -> Result<()> {
        self.run(move |db| {
            if db.execute(
                "UPDATE channels SET token_hash=? WHERE id=?",
                params![hash, id],
            )? == 0
            {
                return Err(MISSING);
            }
            Ok(())
        })
        .await
    }
}

fn in_queue(db: &sql::Connection, id: i64) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM messages WHERE queued=1 AND (channel_id=?1 OR owner_id=?1))",
        [id],
        |r| r.get(0),
    )?)
}
