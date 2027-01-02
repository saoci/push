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

pub(super) fn row(r: &Row) -> Result<Entry> {
    let template: Value =
        serde_json::from_str(r.try_get("template")?).map_err(|_| internal("无法读取消息模板"))?;
    let variables = variables(&template).map_err(|_| internal("无法读取消息模板变量"))?;
    Ok(Entry {
        id: r.try_get("id")?,
        created_at: r.try_get("created_at")?,
        updated_at: r.try_get("updated_at")?,
        variables,
        data: Template {
            name: r.try_get("name")?,
            template,
        },
    })
}

impl Db {
    pub async fn templates(&self) -> Result<Vec<Entry>> {
        self.read(async |db| {
            db.query(
                "SELECT * FROM message_templates ORDER BY updated_at DESC,id DESC",
                &[],
            )
            .await?
            .iter()
            .map(row)
            .collect()
        })
        .await
    }

    pub async fn save_template(&self, id: Option<i64>, mut data: Template) -> Result<Entry> {
        data.name = data.name.trim().to_owned();
        let variables = data.validate()?;
        self.run(async move |tx| {
            let duplicate: bool = tx.query_one(
                "SELECT EXISTS(SELECT 1 FROM message_templates WHERE name=$1 AND id IS DISTINCT FROM $2)",
                &[&data.name,&id],
            ).await?.try_get(0)?;
            if duplicate {
                return Err(Error(StatusCode::CONFLICT, "消息模板名称已存在"));
            }
            let text = data.template.to_string();
            let saved = if let Some(id) = id {
                tx.query_opt(
                    "UPDATE message_templates SET name=$1,template=$2,updated_at=$3 WHERE id=$4
                     RETURNING id,created_at,updated_at",
                    &[&data.name,&text,&now(),&id],
                ).await?.ok_or(NOT_FOUND)?
            } else {
                tx.query_one(
                    "INSERT INTO message_templates(name,template) VALUES($1,$2)
                     RETURNING id,created_at,updated_at",
                    &[&data.name,&text],
                ).await?
            };
            Ok(Entry {id:saved.try_get(0)?, data, variables, created_at:saved.try_get(1)?,updated_at:saved.try_get(2)?})
        })
        .await
    }

    pub async fn delete_template(&self, id: i64) -> Result<()> {
        self.run(async move |db| {
            if db
                .execute("DELETE FROM message_templates WHERE id=$1", &[&id])
                .await?
                == 0
            {
                return Err(NOT_FOUND);
            }
            Ok(())
        })
        .await
    }
}
