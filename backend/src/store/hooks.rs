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

pub(super) fn read(r: &Row) -> Result<Entry> {
    let json_error = |_| internal("无法读取 Webhook 配置");
    Ok(Entry {
        id: r.try_get("id")?,
        created_at: r.try_get("created_at")?,
        unavailable_reason: None,
        hook: Hook {
            name: r.try_get("name")?,
            channel_id: r.try_get("channel_id")?,
            revision: r.try_get("revision")?,
            enabled: r.try_get("enabled")?,
            fields: serde_json::from_str(r.try_get::<_, &str>("fields")?).map_err(json_error)?,
            template: serde_json::from_str(r.try_get::<_, &str>("template")?)
                .map_err(json_error)?,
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

    pub(super) async fn check_target(&self, db: &Transaction<'_>, persist: bool) -> Result<()> {
        let plan = crate::input::Plan {
            body: Default::default(),
            names: vec![],
            queued: self.template["async"].as_bool().unwrap_or(false),
            idempotency: None,
        };
        dispatch::resolve(db, self.channel_id, &plan, persist).await?;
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

pub async fn active_channel(
    db: &Transaction<'_>,
    hash: &str,
    revision: i64,
) -> Result<Option<i64>> {
    Ok(db
        .query_opt(
            "SELECT channel_id FROM hooks WHERE key_hash=$1 AND enabled AND revision=$2",
            &[&hash, &revision],
        )
        .await?
        .ok_or(Error(StatusCode::NOT_FOUND, "Webhook 不存在或已变更"))?
        .try_get(0)?)
}

impl Db {
    pub async fn check_hook(&self, hook: Hook) -> Result<()> {
        self.read(async move |db| {
            hook.check_target(db, settings::read_settings(db).await?.persist)
                .await
        })
        .await
    }

    pub async fn hooks(&self) -> Result<Vec<Entry>> {
        self.read(async |db| {
            let rows = db
                .query("SELECT * FROM hooks ORDER BY id DESC", &[])
                .await?;
            let persist = settings::read_settings(db).await?.persist;
            let mut entries = Vec::with_capacity(rows.len());
            for row in &rows {
                let mut entry = read(row)?;
                entry.unavailable_reason = entry
                    .hook
                    .check_target(db, persist)
                    .await
                    .err()
                    .map(|e| e.1);
                entries.push(entry);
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
        self.run(async move |db| {
            if hook.enabled {
                hook.check_target(db, settings::read_settings(db).await?.persist).await?;
            } else if let Some(channel) = hook.channel_id {
                by_id(db, channel).await?;
            }
            let fields =
                serde_json::to_string(&hook.fields).map_err(|_| invalid("字段格式错误"))?;
            let template = hook.template.to_string();
            let duplicate: bool = db.query_one(
                "SELECT EXISTS(SELECT 1 FROM hooks WHERE name=$1 AND id IS DISTINCT FROM $2)",
                &[&hook.name, &id],
            ).await?.try_get(0)?;
            if duplicate {
                return Err(Error(StatusCode::CONFLICT, "Webhook 名称已存在"));
            }
            if let Some(id) = id {
                let n = db.execute(
                    "UPDATE hooks SET name=$1,channel_id=$2,enabled=$3,fields=$4,template=$5,revision=revision+1 WHERE id=$6",
                    &[&hook.name, &hook.channel_id,&hook.enabled,&fields,&template,&id],
                ).await?;
                if n == 0 {
                    return Err(NOT_FOUND);
                }
                return Ok((id, None));
            }
            let key = auth::random_key()?;
            let row = db.query_one(
                "INSERT INTO hooks(name,channel_id,enabled,fields,template,key_hash)
                 VALUES($1,$2,$3,$4,$5,$6) RETURNING id",
                &[&hook.name,&hook.channel_id,&hook.enabled,&fields,&template,&auth::digest(&key)],
            ).await?;
            Ok((row.try_get(0)?, Some(key)))
        })
        .await
    }

    pub async fn hook(&self, key: String) -> Result<Hook> {
        self.read(async move |db| {
            let record = db
                .query_opt(
                    "SELECT * FROM hooks WHERE enabled AND key_hash=$1",
                    &[&auth::digest(&key)],
                )
                .await?
                .ok_or(NOT_FOUND)?;
            Ok(read(&record)?.hook)
        })
        .await
    }
    pub async fn rotate_hook(&self, id: i64) -> Result<String> {
        self.run(async move |db| {
            let key = auth::random_key()?;
            let n = db
                .execute(
                    "UPDATE hooks SET key_hash=$1 WHERE id=$2",
                    &[&auth::digest(&key), &id],
                )
                .await?;
            if n == 0 {
                return Err(NOT_FOUND);
            }
            Ok(key)
        })
        .await
    }
    pub async fn delete_hook(&self, id: i64) -> Result<()> {
        self.run(async move |db| {
            if db.execute("DELETE FROM hooks WHERE id=$1", &[&id]).await? == 0 {
                return Err(NOT_FOUND);
            }
            Ok(())
        })
        .await
    }
}
