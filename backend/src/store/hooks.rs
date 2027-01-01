use super::*;
use crate::{
    auth,
    input::Input,
    template::{self, Vars},
};
use serde_json::Value;

const NOT_FOUND: Error = Error(StatusCode::NOT_FOUND, "Webhook 不存在或未启用");

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hook {
    pub name: String,
    pub channel_id: i64,
    pub enabled: bool,
    pub fields: Vars,
    pub template: Value,
}

#[derive(Serialize)]
pub struct Entry {
    pub id: i64,
    pub created_at: i64,
    #[serde(flatten)]
    pub hook: Hook,
}

fn read(r: &sql::Row) -> sql::Result<Entry> {
    let json_error =
        |e| sql::Error::FromSqlConversionFailure(0, sql::types::Type::Text, Box::new(e));
    Ok(Entry {
        id: r.get("id")?,
        created_at: r.get("created_at")?,
        hook: Hook {
            name: r.get("name")?,
            channel_id: r.get("channel_id")?,
            enabled: r.get("enabled")?,
            fields: serde_json::from_str(&r.get::<_, String>("fields")?).map_err(json_error)?,
            template: serde_json::from_str(&r.get::<_, String>("template")?).map_err(json_error)?,
        },
    })
}

// Dotted names and array indices cover common alert payloads. Use JSON
// Pointer for keys containing dots, brackets or slashes.
fn extract<'a>(source: &'a Value, path: &str) -> Option<&'a Value> {
    if path == "$" {
        return Some(source);
    }
    if path.starts_with('/') {
        return source.pointer(path);
    }
    let path = path
        .strip_prefix("$.")
        .unwrap_or(path)
        .replace('[', ".")
        .replace(']', "");
    let mut value = source;
    for part in path.split('.') {
        value = if value.is_array() {
            value.get(part.parse::<usize>().ok()?)?
        } else {
            value.get(part)?
        };
    }
    Some(value)
}

impl Hook {
    fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty()
            || self.name.chars().count() > 48
            || self.fields.len() > 32
            || self
                .fields
                .iter()
                .any(|(key, path)| !template::valid_key(key) || path.is_empty() || path.len() > 256)
        {
            return Err(invalid("请检查接口名与字段提取路径，最多 32 个变量"));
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
        serde_json::from_value::<Input>(sample).map_err(|_| invalid("模板字段类型不正确"))?;
        Ok(())
    }

    pub fn transform(&self, doc: &Value) -> Result<Input> {
        let mut vars = Vars::new();
        let mut total = 0;
        for (key, path) in &self.fields {
            let field = extract(doc, path).ok_or_else(|| invalid("请求缺少提取规则指定的字段"))?;
            let value = field
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| field.to_string());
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
    pub async fn hooks(&self) -> Result<Vec<Entry>> {
        self.run(|db| {
            let mut stmt = db.prepare("SELECT * FROM hooks ORDER BY id DESC")?;
            Ok(stmt.query_map([], read)?.collect::<sql::Result<_>>()?)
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
            by_id(db, hook.channel_id)?;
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
                    "UPDATE hooks SET name=?,channel_id=?,enabled=?,fields=?,template=? WHERE id=?",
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
