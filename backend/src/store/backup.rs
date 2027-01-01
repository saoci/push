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

fn inbox(db: &sql::Connection) -> Result<i64> {
    Ok(
        db.query_row("SELECT id FROM channels WHERE kind='inbox'", [], |r| {
            r.get(0)
        })?,
    )
}

fn snapshot(db: &sql::Connection) -> Result<Snapshot> {
    // Bound memory before reading large text columns. The encrypted export also
    // checks the exact serialized size, including JSON escaping and field names.
    let (items, size): (i64, i64) = db.query_row(
        "SELECT
            (SELECT count(*) FROM channels WHERE kind!='inbox') +
            (SELECT count(*) FROM hooks) + (SELECT count(*) FROM message_templates),
            (SELECT coalesce(sum(length(config)+length(secret)+length(target)+length(note)+length(signing_key)),0) FROM channels) +
            (SELECT coalesce(sum(length(recipient)),0) FROM members) +
            (SELECT coalesce(sum(length(fields)+length(template)),0) FROM hooks) +
            (SELECT coalesce(sum(length(template)),0) FROM message_templates)",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if items > MAX_ITEMS as i64 || size > MAX_BYTES as i64 {
        return Err(TOO_LARGE);
    }
    let channels = db
        .prepare("SELECT id FROM channels WHERE kind!='inbox' ORDER BY id")?
        .query_map([], |r| r.get(0))?
        .map(|id| Ok(by_id(db, id?)?.into()))
        .collect::<Result<_>>()?;
    let webhooks = db
        .prepare("SELECT * FROM hooks ORDER BY id")?
        .query_map([], hooks::read)?
        .map(|r| r.map(|entry| entry.hook))
        .collect::<sql::Result<_>>()?;
    let templates = db
        .prepare("SELECT * FROM message_templates ORDER BY id")?
        .query_map([], templates::row)?
        .map(|r| r.map(|entry| entry.data))
        .collect::<sql::Result<_>>()?;
    Ok(Snapshot {
        inbox_id: inbox(db)?,
        channels,
        webhooks,
        templates,
    })
}

fn check_name(
    seen: &mut HashSet<String>,
    exists: &mut sql::CachedStatement,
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
    if exists.exists([name])? {
        conflicts.push(format!("{kind} · {name}"));
    }
    Ok(())
}

impl Snapshot {
    fn inspect(&self, db: &sql::Connection) -> Result<Summary> {
        let mut summary = Summary::default();
        let mut seen = HashSet::new();
        let mut ids = HashSet::from([self.inbox_id]);
        if self.inbox_id <= 0 {
            return Err(invalid("无效的收件箱编号"));
        }
        if self.channels.len() + self.webhooks.len() + self.templates.len() > MAX_ITEMS {
            return Err(TOO_LARGE);
        }
        let mut channels = db.prepare_cached("SELECT 1 FROM channels WHERE name=?")?;
        for ch in &self.channels {
            if ch.id <= 0 || ch.kind == "inbox" || !ids.insert(ch.id) {
                return Err(invalid("备份包含无效或重复的通道编号"));
            }
            check_name(
                &mut seen,
                &mut channels,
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
        let mut hooks = db.prepare_cached("SELECT 1 FROM hooks WHERE name=?")?;
        for hook in &self.webhooks {
            hook.validate()?;
            check_name(
                &mut seen,
                &mut hooks,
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
        let mut templates = db.prepare_cached("SELECT 1 FROM message_templates WHERE name=?")?;
        for t in &self.templates {
            t.validate()?;
            check_name(
                &mut seen,
                &mut templates,
                &mut summary.conflicts,
                "消息模板",
                &t.name,
            )?;
            summary.templates.push(t.name.clone());
        }
        Ok(summary)
    }

    fn stage(
        self,
        tx: &sql::Transaction,
        local: bool,
        commit: bool,
        summary: &mut Summary,
    ) -> Result<Vec<RestoredHook>> {
        let mut ids = HashMap::from([(self.inbox_id, inbox(tx)?)]);
        let (groups, singles): (Vec<_>, Vec<_>) =
            self.channels.into_iter().partition(|c| c.kind == "group");
        for channel in singles.into_iter().chain(groups) {
            let old = channel.id;
            let ch = save_channel(tx, None, channel.edit(&ids)?, local)?;
            ids.insert(old, ch.id);
        }
        let persist = settings::read_settings(tx)?.persist;
        let mut keys = vec![];
        for mut hook in self.webhooks {
            hook.channel_id = hook.channel_id.map(|id| remap(&ids, id)).transpose()?;
            // A formerly active rule may have drifted after a channel was
            // disabled or storage was turned off. Restore it safely as a draft.
            if hook.enabled
                && let Err(err) = hook.check_target(tx, persist)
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
                     VALUES(?,?,?,?,?,?)",
                    params![
                        hook.name,
                        hook.channel_id,
                        hook.enabled,
                        fields,
                        hook.template.to_string(),
                        auth::digest(&key)
                    ],
                )?;
                keys.push(RestoredHook {
                    name: hook.name,
                    key,
                });
            }
        }
        if commit {
            for t in self.templates {
                tx.execute(
                    "INSERT INTO message_templates(name,template) VALUES(?,?)",
                    params![t.name, t.template.to_string()],
                )?;
            }
        }
        Ok(keys)
    }
}

impl Db {
    pub async fn snapshot(&self) -> Result<Snapshot> {
        self.run(|db| {
            let tx = db.transaction()?;
            let backup = snapshot(&tx)?;
            tx.commit()?;
            Ok(backup)
        })
        .await
    }

    pub async fn restore_config(
        &self,
        snapshot: Snapshot,
        fingerprint: String,
        confirm: Option<String>,
        local: bool,
    ) -> Result<Report> {
        self.run(move |db| {
            let tx = db.transaction()?;
            let mut summary = snapshot.inspect(&tx)?;
            let (id, name, revision): (i64, String, i64) = tx.query_row(
                "SELECT id,name,revision FROM channels WHERE is_default=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            summary.default_channel = name;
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
            let persist = settings::read_settings(&tx)?.persist;
            let confirmation =
                auth::digest(&format!("{fingerprint}:{id}:{revision}:{persist}:{local}"));
            if confirm.as_ref().is_some_and(|v| v != &confirmation) {
                return Err(Error(
                    StatusCode::CONFLICT,
                    "备份或本机配置已变更，请重新预览",
                ));
            }
            let imported = confirm.is_some();
            let keys = snapshot.stage(&tx, local, imported, &mut summary)?;
            if imported {
                tx.commit()?;
            } else {
                tx.rollback()?;
            }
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
