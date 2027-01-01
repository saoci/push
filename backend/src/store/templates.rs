//! Saved message bodies. Routes, recipients, credentials and scheduling are
//! deliberately absent from both the stored representation and render result.
use super::*;
use crate::{
    input::Input,
    template::{self, Vars},
};
use serde_json::Value;
use std::collections::BTreeSet;

const NOT_FOUND: Error = Error(StatusCode::NOT_FOUND, "消息模板不存在");

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Template {
    pub name: String,
    pub template: Value,
}

#[derive(Serialize)]
pub struct Entry {
    pub id: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub variables: Vec<String>,
    #[serde(flatten)]
    pub data: Template,
}

fn variables(template: &Value) -> Result<Vec<String>> {
    let obj = template
        .as_object()
        .ok_or_else(|| invalid("消息模板需为 JSON 对象"))?;
    let mut names = BTreeSet::new();
    for (field, value) in obj {
        if !matches!(
            field.as_str(),
            "title" | "description" | "content" | "url" | "render_mode"
        ) {
            return Err(invalid(
                "模板仅支持标题、摘要、正文、链接与正文格式，不可指定目标",
            ));
        }
        let source = value
            .as_str()
            .ok_or_else(|| invalid("消息模板字段均需为字符串"))?;
        for name in template::variables(source) {
            if !template::valid_key(name) || field == "render_mode" {
                return Err(invalid(
                    "变量名限 1 至 64 个字母、数字或下划线，正文格式不可使用变量，字面量 $ 请写成 $$",
                ));
            }
            names.insert(name);
            if names.len() > 32 {
                return Err(invalid("每个消息模板最多使用 32 个不同的变量"));
            }
        }
    }
    Ok(names.into_iter().map(str::to_owned).collect())
}

fn render(template: &Value, values: &Vars) -> Result<Input> {
    serde_json::from_value(template::render(template, values)?)
        .map_err(|_| invalid("消息模板字段格式错误"))
}

impl Template {
    pub fn validate(&self) -> Result<Vec<String>> {
        if self.name.trim().is_empty()
            || self.name.chars().count() > 48
            || self.name.chars().any(char::is_control)
        {
            return Err(invalid("模板名称需为 1 至 48 个字符，不可包含控制字符"));
        }
        let names = variables(&self.template)?;
        let sample = names
            .iter()
            .map(|key| (key.clone(), "x".to_owned()))
            .collect();
        let mut input = render(&self.template, &sample)?;
        // A whole URL may come from one variable. Its real value is validated
        // again during every preview, apply and send.
        if input.url == "x"
            && self.template["url"]
                .as_str()
                .is_some_and(|s| s.starts_with('$'))
        {
            input.url.clear();
        }
        input.normalize(false)?;
        Ok(names)
    }
}

pub fn preview(template: &Value, values: &Vars) -> Result<Body> {
    let expected = variables(template)?;
    if expected.len() != values.len() || expected.iter().any(|name| !values.contains_key(name)) {
        return Err(invalid("请为模板内的每个变量提供值，不可添加其他变量"));
    }
    let input = render(template, values)?;
    let summary_only = input.content.trim().is_empty();
    let mut body = input.normalize(false)?.body;
    // Keep the draft editable without counting a fallback summary as a second body.
    if summary_only {
        body.content.clear();
    }
    Ok(body)
}

pub(super) fn row(r: &sql::Row) -> sql::Result<Entry> {
    let template: Value =
        serde_json::from_str(&r.get::<_, String>("template")?).map_err(|error| {
            sql::Error::FromSqlConversionFailure(0, sql::types::Type::Text, Box::new(error))
        })?;
    let variables = variables(&template).map_err(|_| sql::Error::InvalidQuery)?;
    Ok(Entry {
        id: r.get("id")?,
        created_at: r.get("created_at")?,
        updated_at: r.get("updated_at")?,
        variables,
        data: Template {
            name: r.get("name")?,
            template,
        },
    })
}

impl Db {
    pub async fn templates(&self) -> Result<Vec<Entry>> {
        self.run(|db| {
            let mut stmt =
                db.prepare("SELECT * FROM message_templates ORDER BY updated_at DESC,id DESC")?;
            Ok(stmt.query_map([], row)?.collect::<sql::Result<_>>()?)
        })
        .await
    }

    pub async fn save_template(&self, id: Option<i64>, mut data: Template) -> Result<Entry> {
        data.name = data.name.trim().to_owned();
        let variables = data.validate()?;
        self.run(move |db| {
            let tx = db.transaction()?;
            let duplicate: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM message_templates WHERE name=? AND id!=?)",
                params![data.name, id.unwrap_or(-1)],
                |r| r.get(0),
            )?;
            if duplicate {
                return Err(Error(StatusCode::CONFLICT, "消息模板名称已存在"));
            }
            let text = data.template.to_string();
            let id = if let Some(id) = id {
                let changed = tx.execute(
                    "UPDATE message_templates SET name=?,template=?,updated_at=unixepoch() WHERE id=?",
                    params![data.name, text, id],
                )?;
                if changed == 0 { return Err(NOT_FOUND); }
                id
            } else {
                tx.execute(
                    "INSERT INTO message_templates(name,template) VALUES(?,?)",
                    params![data.name, text],
                )?;
                tx.last_insert_rowid()
            };
            let (created_at, updated_at) = tx.query_row(
                "SELECT created_at,updated_at FROM message_templates WHERE id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            tx.commit()?;
            Ok(Entry {id, data, variables, created_at, updated_at})
        })
        .await
    }

    pub async fn delete_template(&self, id: i64) -> Result<()> {
        self.run(move |db| {
            if db.execute("DELETE FROM message_templates WHERE id=?", [id])? == 0 {
                return Err(NOT_FOUND);
            }
            Ok(())
        })
        .await
    }
}
