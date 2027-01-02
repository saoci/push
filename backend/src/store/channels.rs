use super::*;
use crate::delivery::outbound::Http;
use serde_json::Value;
use std::collections::HashMap;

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
    #[serde(skip)]
    pub revision: i64,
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

fn read_channel(row: &Row) -> Result<Channel> {
    let signing_key: String = row.try_get("signing_key")?;
    Ok(Channel {
        id: row.try_get("id")?,
        revision: row.try_get("revision")?,
        name: row.try_get("name")?,
        kind: row.try_get("kind")?,
        secret: row.try_get("secret")?,
        target: row.try_get("target")?,
        signed: !signing_key.is_empty(),
        signing_key,
        has_token: row.try_get::<_, Option<String>>("token_hash")?.is_some(),
        enabled: row.try_get("enabled")?,
        is_default: row.try_get("is_default")?,
        note: row.try_get("note")?,
        created_at: row.try_get("created_at")?,
        config: serde_json::from_str(row.try_get("config")?)
            .map_err(|_| internal("无法读取通道配置"))?,
        members: Vec::new(),
    })
}

fn member(row: &Row) -> Result<Member> {
    Ok(Member {
        id: row.try_get("member_id")?,
        to: row.try_get("recipient")?,
    })
}

async fn with_members(db: &Transaction<'_>, row: &Row) -> Result<Channel> {
    let mut ch = read_channel(row)?;
    if ch.kind == "group" {
        ch.members = db
            .query(
                "SELECT member_id,recipient FROM members WHERE owner_id=$1 ORDER BY position",
                &[&ch.id],
            )
            .await?
            .iter()
            .map(member)
            .collect::<Result<_>>()?;
    }
    Ok(ch)
}

pub(super) async fn by_id(db: &Transaction<'_>, id: i64) -> Result<Channel> {
    let row = db
        .query_opt("SELECT * FROM channels WHERE id=$1", &[&id])
        .await?
        .ok_or(MISSING)?;
    with_members(db, &row).await
}

// A delivery leaf never needs another round of group expansion.
pub(super) async fn by_ids(db: &Transaction<'_>, ids: &[i64]) -> Result<HashMap<i64, Channel>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    db.query("SELECT * FROM channels WHERE id=ANY($1)", &[&ids])
        .await?
        .iter()
        .map(|row| {
            let channel = read_channel(row)?;
            Ok((channel.id, channel))
        })
        .collect()
}

pub(super) async fn by_names(db: &Transaction<'_>, names: &[String]) -> Result<Vec<Channel>> {
    // Input::normalize has de-duplicated the list. Preserve the caller's order.
    let rows = db
        .query(
            "SELECT * FROM channels WHERE name=ANY($1::text[]) ORDER BY array_position($1, name)",
            &[&names],
        )
        .await?;
    if rows.len() != names.len() {
        return Err(MISSING);
    }
    load_groups(db, rows).await
}

pub(super) async fn list(db: &Transaction<'_>) -> Result<Vec<Channel>> {
    let rows = db.query("SELECT * FROM channels ORDER BY id", &[]).await?;
    load_groups(db, rows).await
}

pub(super) async fn load_groups(db: &Transaction<'_>, rows: Vec<Row>) -> Result<Vec<Channel>> {
    let mut channels = rows.iter().map(read_channel).collect::<Result<Vec<_>>>()?;
    let ids = channels
        .iter()
        .filter(|ch| ch.kind == "group")
        .map(|ch| ch.id)
        .collect::<Vec<_>>();
    if ids.is_empty() {
        return Ok(channels);
    }
    let mut groups = HashMap::<i64, Vec<Member>>::new();
    for row in db.query(
        "SELECT owner_id,member_id,recipient FROM members WHERE owner_id=ANY($1) ORDER BY owner_id,position",
        &[&ids],
    ).await? {
        groups.entry(row.try_get("owner_id")?).or_default().push(member(&row)?);
    }
    for ch in &mut channels {
        ch.members = groups.remove(&ch.id).unwrap_or_default();
    }
    Ok(channels)
}

pub(super) async fn check_default_storage(db: &Transaction<'_>, ch: &Channel) -> Result<()> {
    let members = ch.members.iter().map(|m| m.id).collect::<Vec<_>>();
    let uses_inbox = ch.kind == "inbox"
        || (!members.is_empty()
            && db
                .query_one(
                    "SELECT EXISTS(SELECT 1 FROM channels WHERE id=ANY($1) AND kind='inbox')",
                    &[&members],
                )
                .await?
                .try_get::<_, bool>(0)?);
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

pub(super) async fn validate_members(db: &Transaction<'_>, channels: &[Channel]) -> Result<()> {
    let ids = channels
        .iter()
        .flat_map(|ch| ch.members.iter().map(|m| m.id))
        .collect::<Vec<_>>();
    let members = by_ids(db, &ids).await?;
    for ch in channels {
        validate_group(ch, &members)?;
    }
    Ok(())
}

fn validate_group(ch: &Channel, members: &HashMap<i64, Channel>) -> Result<()> {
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
        let member = members.get(&m.id).ok_or(MISSING)?;
        if member.kind == "group" || !recipients.insert(member, &m.to)? {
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

async fn editable(db: &Transaction<'_>, id: i64, edit: &Edit) -> Result<Channel> {
    let old = by_id(db, id).await?;
    if old.kind == "inbox" || old.kind != edit.kind {
        return Err(invalid("不能修改内置通道或变更类型"));
    }
    check_editable(db, &[id], edit.enabled).await?;
    Ok(old)
}

pub(super) async fn check_editable(db: &Transaction<'_>, ids: &[i64], enabled: bool) -> Result<()> {
    if !enabled {
        let required: bool = db
            .query_one(
                "SELECT EXISTS(SELECT 1 FROM channels WHERE is_default AND id=ANY($1)
                UNION ALL SELECT 1 FROM members JOIN channels ON channels.id=owner_id
                WHERE member_id=ANY($1) AND is_default)",
                &[&ids],
            )
            .await?
            .try_get(0)?;
        if required {
            return Err(invalid("请先设置其他默认通道"));
        }
    }
    if in_queue(db, ids).await? {
        return Err(invalid("该通道有排队任务，请稍后修改"));
    }
    Ok(())
}

async fn write_channel(tx: &Transaction<'_>, id: Option<i64>, ch: &Channel) -> Result<i64> {
    let config = serde_json::to_string(&ch.config).map_err(|_| invalid("配置格式错误"))?;
    let saved = if let Some(id) = id {
        tx.execute(
            "UPDATE channels SET name=$1,secret=$2,target=$3,enabled=$4,note=$5,signing_key=$6,
             config=$7,revision=revision+1 WHERE id=$8",
            &[
                &ch.name,
                &ch.secret,
                &ch.target,
                &ch.enabled,
                &ch.note,
                &ch.signing_key,
                &config,
                &id,
            ],
        )
        .await?;
        tx.execute("DELETE FROM members WHERE owner_id=$1", &[&id])
            .await?;
        id
    } else {
        tx.query_one(
            "INSERT INTO channels(name,kind,secret,target,enabled,note,signing_key,config,created_at)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9) RETURNING id",
            &[&ch.name,&ch.kind,&ch.secret,&ch.target,&ch.enabled,&ch.note,&ch.signing_key,&config,&now()]
        ).await?.try_get(0)?
    };
    if !ch.members.is_empty() {
        let ids = ch.members.iter().map(|m| m.id).collect::<Vec<_>>();
        let recipients = ch.members.iter().map(|m| m.to.as_str()).collect::<Vec<_>>();
        tx.execute(
            "INSERT INTO members(owner_id,member_id,recipient,position)
             SELECT $1,member_id,recipient,ordinality-1
             FROM unnest($2::bigint[], $3::text[]) WITH ORDINALITY AS m(member_id,recipient,ordinality)",
            &[&saved, &ids, &recipients],
        ).await?;
    }
    Ok(saved)
}

pub(super) async fn save_channel(
    tx: &Transaction<'_>,
    id: Option<i64>,
    edit: Edit,
    local: bool,
) -> Result<Channel> {
    let old = match id {
        Some(id) => editable(tx, id, &edit).await?,
        None => Channel::default(),
    };
    let ch = edit.merge(old)?;
    validate_members(tx, std::slice::from_ref(&ch)).await?;
    if ch.is_default && !settings::read_settings(tx).await?.persist {
        check_default_storage(tx, &ch).await?;
    }
    crate::delivery::validate(&ch, local)?;
    let saved = write_channel(tx, id, &ch).await?;
    if id.is_some() && ch.kind != "group" {
        // A change to the default recipient or $to template can merge two
        // previously distinct members. Roll back the entire edit on conflict.
        let rows = tx.query(
            "SELECT * FROM channels WHERE id IN (SELECT owner_id FROM members WHERE member_id=$1)",
            &[&saved],
        ).await?;
        let groups = load_groups(tx, rows).await?;
        validate_members(tx, &groups).await?;
    }
    by_id(tx, saved).await
}

impl Db {
    pub async fn channels(&self) -> Result<Vec<Channel>> {
        self.read(async |db| list(db).await).await
    }

    pub async fn save(&self, id: Option<i64>, edit: Edit, local: bool) -> Result<Channel> {
        self.run(async move |tx| save_channel(tx, id, edit, local).await)
            .await
    }

    pub async fn set_default(&self, id: i64) -> Result<()> {
        self.run(async move |tx| {
            let mut ch = by_id(tx, id).await?;
            if !ch.enabled {
                return Err(invalid("请先启用通道与所有成员"));
            }
            ch.is_default = true;
            validate_members(tx, std::slice::from_ref(&ch)).await?;
            if !settings::read_settings(tx).await?.persist {
                check_default_storage(tx, &ch).await?;
            }
            tx.execute("UPDATE channels SET is_default=false WHERE is_default", &[])
                .await?;
            tx.execute("UPDATE channels SET is_default=true WHERE id=$1", &[&id])
                .await?;
            Ok(())
        })
        .await
    }

    pub async fn delete(&self, id: i64) -> Result<()> {
        self.run(async move |db| {
            let old = by_id(db, id).await?;
            if old.kind == "inbox" || old.is_default {
                return Err(invalid("不能删除内置通道或默认通道"));
            }
            if in_queue(db, &[id]).await? {
                return Err(invalid("该通道有排队任务，请稍后删除"));
            }
            let referenced: bool = db
                .query_one(
                    "SELECT EXISTS(SELECT 1 FROM members WHERE member_id=$1
                 UNION ALL SELECT 1 FROM hooks WHERE channel_id=$1
                 UNION ALL SELECT 1 FROM monitors WHERE channel_id=$1)",
                    &[&id],
                )
                .await?
                .try_get(0)?;
            if referenced {
                return Err(invalid("请先解除群组、Webhook 或服务监控对该通道的引用"));
            }
            if db
                .query_opt(
                    "SELECT 1 FROM dns_accounts WHERE channel_id=$1 LIMIT 1",
                    &[&id],
                )
                .await?
                .is_some()
            {
                return Err(invalid("请先解除 DNS 账号对该通道的引用"));
            }
            db.execute("DELETE FROM channels WHERE id=$1", &[&id])
                .await?;
            Ok(())
        })
        .await
    }

    pub async fn token(&self, id: i64, hash: Option<String>) -> Result<()> {
        self.run(async move |db| {
            if db
                .execute(
                    "UPDATE channels SET token_hash=$1 WHERE id=$2",
                    &[&hash, &id],
                )
                .await?
                == 0
            {
                return Err(MISSING);
            }
            Ok(())
        })
        .await
    }
}

async fn in_queue(db: &Transaction<'_>, ids: &[i64]) -> Result<bool> {
    Ok(db
        .query_one(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE queued AND (channel_id=ANY($1) OR owner_id=ANY($1)))",
            &[&ids],
        )
        .await?
        .try_get(0)?)
}
