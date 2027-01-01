//! Accept the legacy wire format only on the explicitly configured push paths.
use crate::{Error, Result, Shared, auth, input::Input, invalid};
use axum::{
    body::Bytes,
    extract::{FromRequest, Multipart, Request, multipart::MultipartError},
    http::{Method, StatusCode, header},
};
use serde::{Deserialize, de};
use serde_json::{Map, Value};

pub fn aliases(value: &str) -> std::result::Result<Vec<String>, &'static str> {
    let mut names = vec![String::from("admin")];
    for name in value.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if name.len() > 64
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            || matches!(name, "." | "..")
            || names.len() > 32
        {
            return Err("PUSH_ALIASES 最多 32 个名称，限英文、数字、下划线、点和短横线");
        }
        if !names.iter().any(|existing| existing == name) {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

#[derive(Default)]
struct Fields(Map<String, Value>);

impl Fields {
    fn insert(&mut self, name: &str, mut value: Value, form: bool) -> Result<()> {
        if value.is_null() {
            return Ok(());
        }
        let mut key = name.to_ascii_lowercase();
        match key.as_str() {
            "title" | "content" | "description" | "desp" | "short" | "url" | "to" | "openid"
            | "channel" | "token" | "render_mode" => (),
            "format" => key = "render_mode".into(),
            "async" if form => {
                value = match value.as_str() {
                    Some("true" | "1") => Value::Bool(true),
                    Some("false" | "0" | "") => Value::Bool(false),
                    _ => return Err(invalid("async 需要布尔值")),
                }
            }
            "channels" if form => {
                value = serde_json::from_str(value.as_str().unwrap_or_default())
                    .map_err(|_| invalid("channels 需要 JSON 数组"))?;
                if !value.is_array() {
                    return Err(invalid("channels 需要 JSON 数组"));
                }
            }
            "channels" | "async" => (),
            _ => return Ok(()),
        }
        if self.0.insert(key, value).is_some() {
            return Err(invalid("重复或冲突的推送字段"));
        }
        Ok(())
    }

    fn form(&mut self, data: &[u8]) -> Result<()> {
        let pairs: Vec<(String, String)> =
            serde_urlencoded::from_bytes(data).map_err(|_| invalid("表单字段错误"))?;
        for (name, value) in pairs {
            self.insert(&name, Value::String(value), true)?;
        }
        Ok(())
    }
}

// Deserialize directly from the map stream so duplicate keys cannot silently
// replace a destination before case normalization.
impl<'de> Deserialize<'de> for Fields {
    fn deserialize<D: de::Deserializer<'de>>(de: D) -> std::result::Result<Self, D::Error> {
        struct Visitor;
        impl<'de> de::Visitor<'de> for Visitor {
            type Value = Fields;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a push object")
            }
            fn visit_map<M: de::MapAccess<'de>>(
                self,
                mut map: M,
            ) -> std::result::Result<Fields, M::Error> {
                let mut fields = Fields::default();
                while let Some((key, value)) = map.next_entry::<String, Value>()? {
                    fields
                        .insert(&key, value, false)
                        .map_err(|e| de::Error::custom(e.1))?;
                }
                Ok(fields)
            }
        }
        de.deserialize_map(Visitor)
    }
}

fn multipart_error(e: MultipartError) -> Error {
    Error(e.status(), "Multipart 表单格式错误或请求体过大")
}

async fn post(app: &Shared, req: Request) -> Result<Fields> {
    let mime = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let mut fields = Fields::default();
    if mime == "multipart/form-data" {
        let mut form = Multipart::from_request(req, app)
            .await
            .map_err(|_| invalid("Multipart 表单格式错误"))?;
        while let Some(field) = form.next_field().await.map_err(multipart_error)? {
            if field.file_name().is_some() {
                return Err(invalid("兼容接口仅接受文本字段"));
            }
            let key = field
                .name()
                .ok_or_else(|| invalid("缺少表单字段名"))?
                .to_owned();
            let bytes = field.bytes().await.map_err(multipart_error)?;
            let text = std::str::from_utf8(&bytes).map_err(|_| invalid("表单需要 UTF-8 编码"))?;
            fields.insert(&key, Value::String(text.into()), true)?;
        }
    } else {
        let bytes = Bytes::from_request(req, app)
            .await
            .map_err(|_| Error(StatusCode::PAYLOAD_TOO_LARGE, "请求体过大"))?;
        match mime.as_str() {
            "application/json" => {
                fields = serde_json::from_slice(&bytes)
                    .map_err(|_| invalid("JSON 格式错误或推送字段重复"))?
            }
            "application/x-www-form-urlencoded" => fields.form(&bytes)?,
            _ => {
                return Err(Error(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "请使用 JSON 或表单",
                ));
            }
        }
    }
    Ok(fields)
}

pub async fn parse(app: &Shared, req: Request) -> Result<(auth::Scope, Input)> {
    let key = req
        .uri()
        .path()
        .strip_prefix('/')
        .filter(|s| !s.contains('/'))
        .and_then(|s| s.strip_suffix(".send"))
        .map(str::to_owned);
    let header = auth::credential(req.headers()).map(str::to_owned);
    let mut query = Fields::default();
    query.form(req.uri().query().unwrap_or_default().as_bytes())?;
    let mut fields = match *req.method() {
        Method::GET => query,
        Method::POST => {
            let mut body = post(app, req).await?;
            for (key, value) in query.0 {
                if body.0.get(&key).is_some_and(|v| v != &value) {
                    return Err(invalid("查询参数与请求体冲突"));
                }
                body.0.insert(key, value);
            }
            body
        }
        _ => return Err(Error(StatusCode::METHOD_NOT_ALLOWED, "请使用 GET 或 POST")),
    };
    let token = fields.0.remove("token");
    let body_key = match &token {
        Some(v) => Some(v.as_str().ok_or_else(|| invalid("令牌应为字符串"))?),
        None => None,
    };
    let mut keys = [key.as_deref(), header.as_deref(), body_key]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty());
    let key = keys.next().ok_or(auth::DENIED)?;
    if keys.any(|s| s != key) {
        return Err(invalid("请求中存在不同的推送令牌"));
    }
    let scope = auth::authorize(app, key)?;
    let mut input: Input =
        serde_json::from_value(fields.0.into()).map_err(|_| invalid("推送字段类型错误"))?;
    if !input.to.is_empty() && !input.openid.is_empty() && input.to != input.openid {
        return Err(invalid("to 和 openid 指向不同接收人"));
    }
    if [
        &input.content,
        &input.desp,
        &input.description,
        &input.short,
    ]
    .iter()
    .all(|s| s.is_empty())
    {
        input.content = std::mem::take(&mut input.title);
    }
    Ok((scope, input))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_configured_names_get_compatibility_routes() {
        assert_eq!(aliases("").unwrap(), ["admin"]);
        assert_eq!(
            aliases("ci, root,admin,ci").unwrap(),
            ["admin", "ci", "root"]
        );
        for bad in ["../a", "{name}", "..", "a/b"] {
            assert!(aliases(bad).is_err());
        }
    }
}
