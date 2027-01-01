use super::*;
use crate::{
    auth,
    input::Input,
    template::{self, Vars},
};
use serde_json::Value;
use std::collections::BTreeMap;

mod fields;
pub use fields::Field;

const NOT_FOUND: Error = Error(StatusCode::NOT_FOUND, "Webhook 不存在或未启用");

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hook {
    pub name: String,
    // Missing targets must fail closed. Only an explicit null follows the default.
    #[serde(deserialize_with = "Option::<i64>::deserialize")]
    pub channel_id: Option<i64>,
    #[serde(skip)]
    pub revision: i64,
    pub enabled: bool,
    pub fields: BTreeMap<String, Field>,
    pub template: Value,
}

#[derive(Serialize)]
pub struct Entry {
    pub id: i64,
    pub created_at: i64,
    pub unavailable_reason: Option<&'static str>,
    #[serde(flatten)]
    pub hook: Hook,
}

// Before v3, * and ? always meant literal object keys. Keep that behavior
// across edits and backup/restore, without relying on SQLite JSON functions.
pub(super) fn preserve_literal_fields(tx: &sql::Transaction) -> sql::Result<()> {
    let rows = tx
        .prepare("SELECT id,fields FROM hooks WHERE instr(fields,'*')>0 OR instr(fields,'?')>0")?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .collect::<sql::Result<Vec<_>>>()?;
    for (id, text) in rows {
        let mut fields: BTreeMap<String, Value> =
            serde_json::from_str(&text).map_err(|_| sql::Error::InvalidQuery)?;
        for field in fields.values_mut() {
            if let Some(path) = field.as_str()
                && !path.starts_with('/')
                && path.contains(['*', '?'])
            {
                *field = serde_json::json!({"path":path,"literal":true});
            }
        }
        let text = serde_json::to_string(&fields).map_err(|_| sql::Error::InvalidQuery)?;
        tx.execute("UPDATE hooks SET fields=? WHERE id=?", params![text, id])?;
    }
    Ok(())
}

pub(super) fn read(r: &sql::Row) -> sql::Result<Entry> {
    let json_error =
        |e| sql::Error::FromSqlConversionFailure(0, sql::types::Type::Text, Box::new(e));
    Ok(Entry {
        id: r.get("id")?,
        created_at: r.get("created_at")?,
        unavailable_reason: None,
        hook: Hook {
            name: r.get("name")?,
            channel_id: r.get("channel_id")?,
            revision: r.get("revision")?,
            enabled: r.get("enabled")?,
            fields: serde_json::from_str(&r.get::<_, String>("fields")?).map_err(json_error)?,
            template: serde_json::from_str(&r.get::<_, String>("template")?).map_err(json_error)?,
        },
    })
}

impl Hook {
    pub fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty()
            || self.name.chars().count() > 48
            || self.fields.len() > 32
            || self.fields.keys().any(|key| !template::valid_key(key))
        {
            return Err(invalid("请检查接口名与字段提取路径，最多 32 个变量"));
        }
        for field in self.fields.values() {
            field.validate()?;
        }
        let obj = self
            .template
            .as_object()
            .ok_or_else(|| invalid("消息模板需为 JSON 对象"))?;
        if obj.keys().any(|k| {
            !matches!(
                k.as_str(),
                "title" | "description" | "content" | "url" | "render_mode" | "async"
            )
        }) || !obj.contains_key("content") && !obj.contains_key("description")
        {
            return Err(invalid(
                "模板仅支持标题、摘要、正文、链接、格式与异步开关，请勿指定目标",
            ));
        }
        let vars = self
            .fields
            .keys()
            .map(|k| (k.clone(), "preview".to_owned()))
            .collect();
        let sample = template::render(&self.template, &vars)?;
        let mut input =
            serde_json::from_value::<Input>(sample).map_err(|_| invalid("模板字段类型不正确"))?;
        // The actual event supplies the URL and possibly the display format.
        if self.template["url"]
            .as_str()
            .is_some_and(|s| s.contains('$'))
        {
            input.url.clear();
        }
        if self.template["render_mode"]
            .as_str()
            .is_some_and(|s| s.contains('$'))
        {
            input.render_mode.clear();
        }
        input.normalize(false)?;
        Ok(())
    }

    pub(super) fn check_target(&self, db: &sql::Connection, persist: bool) -> Result<()> {
        let plan = crate::input::Plan {
            body: Default::default(),
            names: vec![],
            queued: self.template["async"].as_bool().unwrap_or(false),
            idempotency: None,
        };
        dispatch::resolve(db, self.channel_id, &plan, persist)?;
        Ok(())
    }

    pub fn transform(&self, doc: &Value) -> Result<Input> {
        let mut vars = Vars::new();
        let mut total = 0;
        let mut wildcard_budget = 1_000_000;
        for (key, field) in &self.fields {
            let value = field.extract(doc, &mut wildcard_budget)?;
            total += value.len();
            if total > 131072 {
                return Err(invalid("提取结果过大"));
            }
            vars.insert(key.clone(), value);
        }
        serde_json::from_value(template::render(&self.template, &vars)?)
            .map_err(|_| invalid("请检查模板字段"))
    }
}

impl Db {
    pub async fn check_hook(&self, hook: Hook) -> Result<()> {
        self.run(move |db| hook.check_target(db, settings::read_settings(db)?.persist))
            .await
    }

    pub async fn hooks(&self) -> Result<Vec<Entry>> {
        self.run(|db| {
            let mut stmt = db.prepare("SELECT * FROM hooks ORDER BY id DESC")?;
            let mut entries = stmt.query_map([], read)?.collect::<sql::Result<Vec<_>>>()?;
            let persist = settings::read_settings(db)?.persist;
            for entry in &mut entries {
                entry.unavailable_reason = entry.hook.check_target(db, persist).err().map(|e| e.1);
            }
            Ok(entries)
        })
        .await
    }

    pub async fn save_hook(
        &self,
        id: Option<i64>,
        mut hook: Hook,
    ) -> Result<(i64, Option<String>)> {
        hook.name = hook.name.trim().to_owned();
        hook.validate()?;
        self.run(move |db| {
            if hook.enabled {
                hook.check_target(db, settings::read_settings(db)?.persist)?;
            } else if let Some(channel) = hook.channel_id {
                by_id(db, channel)?;
            }
            let fields =
                serde_json::to_string(&hook.fields).map_err(|_| invalid("字段格式错误"))?;
            let template = hook.template.to_string();
            let duplicate: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM hooks WHERE name=? AND id!=?)",
                params![hook.name, id.unwrap_or(-1)],
                |r| r.get(0),
            )?;
            if duplicate {
                return Err(Error(StatusCode::CONFLICT, "Webhook 名称已存在"));
            }
            if let Some(id) = id {
                let n = db.execute(
                    "UPDATE hooks SET name=?,channel_id=?,enabled=?,fields=?,template=?,revision=revision+1 WHERE id=?",
                    params![
                        hook.name,
                        hook.channel_id,
                        hook.enabled,
                        fields,
                        template,
                        id
                    ],
                )?;
                if n == 0 {
                    return Err(NOT_FOUND);
                }
                return Ok((id, None));
            }
            let key = auth::random_key()?;
            db.execute(
                "INSERT INTO hooks(name,channel_id,enabled,fields,template,key_hash)
                 VALUES(?,?,?,?,?,?)",
                params![
                    hook.name,
                    hook.channel_id,
                    hook.enabled,
                    fields,
                    template,
                    auth::digest(&key)
                ],
            )?;
            Ok((db.last_insert_rowid(), Some(key)))
        })
        .await
    }

    pub async fn hook(&self, key: String) -> Result<Hook> {
        self.run(move |db| {
            let record = db
                .query_row(
                    "SELECT * FROM hooks WHERE enabled=1 AND key_hash=?",
                    [auth::digest(&key)],
                    read,
                )
                .optional()?
                .ok_or(NOT_FOUND)?;
            Ok(record.hook)
        })
        .await
    }
    pub async fn rotate_hook(&self, id: i64) -> Result<String> {
        self.run(move |db| {
            let key = auth::random_key()?;
            let n = db.execute(
                "UPDATE hooks SET key_hash=? WHERE id=?",
                params![auth::digest(&key), id],
            )?;
            if n == 0 {
                return Err(NOT_FOUND);
            }
            Ok(key)
        })
        .await
    }
    pub async fn delete_hook(&self, id: i64) -> Result<()> {
        self.run(move |db| {
            if db.execute("DELETE FROM hooks WHERE id=?", [id])? == 0 {
                return Err(NOT_FOUND);
            }
            Ok(())
        })
        .await
    }
}
