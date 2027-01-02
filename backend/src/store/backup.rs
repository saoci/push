//! Configuration only. Delivery credentials never pass through the public
//! Channel serializer, and no authority or history is copied to the new host.
use super::*;
use crate::{
    auth,
    store::channels::{Config, Member, save_channel},
};
use hooks::Hook;
use std::collections::{HashMap, HashSet};
use templates::Template;

const MAX_ITEMS: usize = 4096;
pub const MAX_BYTES: usize = 4 * 1024 * 1024;
pub const TOO_LARGE: Error = Error(StatusCode::PAYLOAD_TOO_LARGE, "配置超过备份容量上限");

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    inbox_id: i64,
    channels: Vec<SavedChannel>,
    webhooks: Vec<Hook>,
    templates: Vec<Template>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedChannel {
    id: i64,
    name: String,
    kind: String,
    enabled: bool,
    note: String,
    secret: String,
    signing_key: String,
    target: String,
    config: Config,
    members: Vec<Member>,
}

impl From<Channel> for SavedChannel {
    fn from(ch: Channel) -> Self {
        Self {
            id: ch.id,
            name: ch.name,
            kind: ch.kind,
            enabled: ch.enabled,
            note: ch.note,
            secret: ch.secret,
            signing_key: ch.signing_key,
            target: ch.target,
            config: ch.config,
            members: ch.members,
        }
    }
}

fn remap(ids: &HashMap<i64, i64>, old: i64) -> Result<i64> {
    ids.get(&old)
        .copied()
        .ok_or_else(|| invalid("备份引用的通道不存在或群组嵌套"))
}

impl SavedChannel {
    fn edit(mut self, ids: &HashMap<i64, i64>) -> Result<Edit> {
        for member in &mut self.members {
            member.id = remap(ids, member.id)?;
        }
        Ok(Edit {
            name: self.name,
            kind: self.kind,
            enabled: self.enabled,
            note: Some(self.note),
            secret: self.secret,
            clear_secret: false,
            target: self.target,
            signing_key: Some(self.signing_key),
            config: Some(self.config),
            members: Some(self.members),
        })
    }
}

#[derive(Serialize, Default)]
pub struct Summary {
    channels: Vec<String>,
    groups: Vec<String>,
    webhooks: Vec<String>,
    templates: Vec<String>,
    follows_default: Vec<String>,
    default_channel: String,
    conflicts: Vec<String>,
    disabled_hooks: Vec<String>,
}

#[derive(Serialize)]
pub struct RestoredHook {
    name: String,
    key: String,
}

#[derive(Serialize, Default)]
pub struct Report {
    summary: Summary,
    confirmation: Option<String>,
    imported: bool,
    keys: Vec<RestoredHook>,
}

async fn inbox(db: &Transaction<'_>) -> Result<i64> {
    Ok(db
        .query_one("SELECT id FROM channels WHERE kind='inbox'", &[])
        .await?
        .try_get(0)?)
}

async fn snapshot(db: &Transaction<'_>) -> Result<Snapshot> {
    // Bound memory before reading large text columns. The encrypted export also
    // checks the exact serialized size, including JSON escaping and field names.
    let row = db.query_one(
        "SELECT
            (SELECT count(*) FROM channels WHERE kind!='inbox') +
            (SELECT count(*) FROM hooks) + (SELECT count(*) FROM message_templates),
            (SELECT coalesce(sum(octet_length(config)+octet_length(secret)+octet_length(target)+octet_length(note)+octet_length(signing_key)),0) FROM channels) +
            (SELECT coalesce(sum(octet_length(recipient)),0) FROM members) +
            (SELECT coalesce(sum(octet_length(fields)+octet_length(template)),0) FROM hooks) +
            (SELECT coalesce(sum(octet_length(template)),0) FROM message_templates)",
        &[],
    ).await?;
    if row.try_get::<_, i64>(0)? > MAX_ITEMS as i64 || row.try_get::<_, i64>(1)? > MAX_BYTES as i64
    {
        return Err(TOO_LARGE);
    }
    let channels = channels::list(db)
        .await?
        .into_iter()
        .filter(|ch| ch.kind != "inbox")
        .map(SavedChannel::from)
        .collect();
    let webhooks = db
        .query("SELECT * FROM hooks ORDER BY id", &[])
        .await?
        .iter()
        .map(|r| Ok(hooks::read(r)?.hook))
        .collect::<Result<_>>()?;
    let templates = db
        .query("SELECT * FROM message_templates ORDER BY id", &[])
        .await?
        .iter()
        .map(|r| Ok(templates::row(r)?.data))
        .collect::<Result<_>>()?;
    Ok(Snapshot {
        inbox_id: inbox(db).await?,
        channels,
        webhooks,
        templates,
    })
}

async fn conflicts(db: &Transaction<'_>, sql: &str, names: Vec<&str>) -> Result<HashSet<String>> {
    db.query(sql, &[&names])
        .await?
        .iter()
        .map(|r| Ok(r.try_get(0)?))
        .collect()
}

fn check_name(
    seen: &mut HashSet<String>,
    existing: &HashSet<String>,
    conflicts: &mut Vec<String>,
    kind: &str,
    name: &str,
) -> Result<()> {
    if name != name.trim()
        || name.is_empty()
        || name.chars().count() > 48
        || name.chars().any(char::is_control)
        || !seen.insert(name.to_owned())
    {
        return Err(invalid("备份包含无效名称或重复配置"));
    }
    if existing.contains(name) {
        conflicts.push(format!("{kind} · {name}"));
    }
    Ok(())
}

impl Snapshot {
    async fn inspect(&self, db: &Transaction<'_>) -> Result<Summary> {
        let mut summary = Summary::default();
        let mut seen = HashSet::new();
        let mut ids = HashSet::from([self.inbox_id]);
        if self.inbox_id <= 0 {
            return Err(invalid("无效的收件箱编号"));
        }
        if self.channels.len() + self.webhooks.len() + self.templates.len() > MAX_ITEMS {
            return Err(TOO_LARGE);
        }
        let channels = conflicts(
            db,
            "SELECT name FROM channels WHERE name=ANY($1)",
            self.channels
                .iter()
                .map(|value| value.name.as_str())
                .collect(),
        )
        .await?;
        for ch in &self.channels {
            if ch.id <= 0 || ch.kind == "inbox" || !ids.insert(ch.id) {
                return Err(invalid("备份包含无效或重复的通道编号"));
            }
            check_name(
                &mut seen,
                &channels,
                &mut summary.conflicts,
                "通道",
                &ch.name,
            )?;
            if ch.kind == "group" {
                summary.groups.push(ch.name.clone());
            } else {
                summary.channels.push(ch.name.clone());
            }
        }
        seen.clear();
        let hooks = conflicts(
            db,
            "SELECT name FROM hooks WHERE name=ANY($1)",
            self.webhooks
                .iter()
                .map(|value| value.name.as_str())
                .collect(),
        )
        .await?;
        for hook in &self.webhooks {
            hook.validate()?;
            check_name(
                &mut seen,
                &hooks,
                &mut summary.conflicts,
                "Webhook",
                &hook.name,
            )?;
            summary.webhooks.push(hook.name.clone());
            if hook.channel_id.is_none() {
                summary.follows_default.push(hook.name.clone());
            }
        }
        seen.clear();
        let templates = conflicts(
            db,
            "SELECT name FROM message_templates WHERE name=ANY($1)",
            self.templates
                .iter()
                .map(|value| value.name.as_str())
                .collect(),
        )
        .await?;
        for t in &self.templates {
            t.validate()?;
            check_name(
                &mut seen,
                &templates,
                &mut summary.conflicts,
                "消息模板",
                &t.name,
            )?;
            summary.templates.push(t.name.clone());
        }
        Ok(summary)
    }

    async fn stage(
        self,
        tx: &Transaction<'_>,
        local: bool,
        commit: bool,
        summary: &mut Summary,
    ) -> Result<Vec<RestoredHook>> {
        let mut ids = HashMap::from([(self.inbox_id, inbox(tx).await?)]);
        let (groups, singles): (Vec<_>, Vec<_>) =
            self.channels.into_iter().partition(|c| c.kind == "group");
        for channel in singles.into_iter().chain(groups) {
            let old = channel.id;
            let ch = save_channel(tx, None, channel.edit(&ids)?, local).await?;
            ids.insert(old, ch.id);
        }
        let persist = settings::read_settings(tx).await?.persist;
        let mut keys = vec![];
        for mut hook in self.webhooks {
            hook.channel_id = hook.channel_id.map(|id| remap(&ids, id)).transpose()?;
            // A formerly active rule may have drifted after a channel was
            // disabled or storage was turned off. Restore it safely as a draft.
            if hook.enabled
                && let Err(err) = hook.check_target(tx, persist).await
            {
                if err.0 != StatusCode::BAD_REQUEST {
                    return Err(err);
                }
                hook.enabled = false;
                summary.disabled_hooks.push(hook.name.clone());
            }
            if commit {
                let key = auth::random_key()?;
                let fields = serde_json::to_string(&hook.fields)
                    .map_err(|_| invalid("Webhook 字段格式错误"))?;
                tx.execute(
                    "INSERT INTO hooks(name,channel_id,enabled,fields,template,key_hash)
                     VALUES($1,$2,$3,$4,$5,$6)",
                    &[
                        &hook.name,
                        &hook.channel_id,
                        &hook.enabled,
                        &fields,
                        &hook.template.to_string(),
                        &auth::digest(&key),
                    ],
                )
                .await?;
                keys.push(RestoredHook {
                    name: hook.name,
                    key,
                });
            }
        }
        if commit {
            for t in self.templates {
                tx.execute(
                    "INSERT INTO message_templates(name,template) VALUES($1,$2)",
                    &[&t.name, &t.template.to_string()],
                )
                .await?;
            }
        }
        Ok(keys)
    }
}

impl Db {
    pub async fn snapshot(&self) -> Result<Snapshot> {
        self.read(async |db| snapshot(db).await).await
    }

    pub async fn restore_config(
        &self,
        snapshot: Snapshot,
        fingerprint: String,
        confirm: Option<String>,
        local: bool,
    ) -> Result<Report> {
        let imported = confirm.is_some();
        self.write(imported, async move |tx| {
            let mut summary = snapshot.inspect(tx).await?;
            let default = tx
                .query_one(
                    "SELECT id,name,revision FROM channels WHERE is_default",
                    &[],
                )
                .await?;
            let id: i64 = default.try_get(0)?;
            let revision: i64 = default.try_get(2)?;
            summary.default_channel = default.try_get(1)?;
            if !summary.conflicts.is_empty() {
                if confirm.is_some() {
                    return Err(Error(
                        StatusCode::CONFLICT,
                        "存在同名配置，请重新预览并处理冲突",
                    ));
                }
                return Ok(Report {
                    summary,
                    ..Default::default()
                });
            }
            let persist = settings::read_settings(tx).await?.persist;
            let confirmation =
                auth::digest(&format!("{fingerprint}:{id}:{revision}:{persist}:{local}"));
            if confirm.as_ref().is_some_and(|v| v != &confirmation) {
                return Err(Error(
                    StatusCode::CONFLICT,
                    "备份或本机配置已变更，请重新预览",
                ));
            }
            let keys = snapshot.stage(tx, local, imported, &mut summary).await?;
            Ok(Report {
                summary,
                confirmation: (!imported).then_some(confirmation),
                imported,
                keys,
            })
        })
        .await
    }
}
