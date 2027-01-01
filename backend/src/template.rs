//! Render JSON values, never interpolate into JSON source or re-evaluate user input.
use crate::{Result, invalid};
use serde_json::Value;
use std::collections::BTreeMap;

pub type Vars = BTreeMap<String, String>;

pub fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub fn render(template: &Value, vars: &Vars) -> Result<Value> {
    fn consume(budget: &mut usize, n: usize) -> Result<()> {
        *budget = budget
            .checked_sub(n)
            .ok_or_else(|| invalid("渲染后的模板过大"))?;
        Ok(())
    }
    fn interpolate(source: &str, vars: &Vars, budget: &mut usize) -> Result<String> {
        let mut s = source;
        let mut out = String::new();
        while let Some((before, rest)) = s.split_once('$') {
            consume(budget, before.len())?;
            out.push_str(before);
            if let Some(tail) = rest.strip_prefix('$') {
                consume(budget, 1)?;
                out.push('$');
                s = tail;
                continue;
            }
            let n = rest
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                .count();
            let value = vars
                .get(&rest[..n])
                .ok_or_else(|| invalid("模板中存在未知变量，字面量 $ 请写成 $$"))?;
            consume(budget, value.len())?;
            out.push_str(value);
            s = &rest[n..];
        }
        consume(budget, s.len())?;
        out.push_str(s);
        Ok(out)
    }
    fn visit(v: &mut Value, vars: &Vars, budget: &mut usize, depth: usize) -> Result<()> {
        if depth > 24 {
            return Err(invalid("模板层级过深"));
        }
        match v {
            Value::Object(map) => {
                for val in map.values_mut() {
                    visit(val, vars, budget, depth + 1)?;
                }
            }
            Value::Array(arr) => {
                for val in arr {
                    visit(val, vars, budget, depth + 1)?;
                }
            }
            Value::String(s) => *s = interpolate(s, vars, budget)?,
            _ => (),
        }
        Ok(())
    }
    let mut data = template.clone();
    visit(&mut data, vars, &mut 131072, 0)?;
    Ok(data)
}

pub fn check_outbound(template: &Value) -> Result<()> {
    if !template.is_object() {
        return Err(invalid("请求模板需为 JSON 对象"));
    }
    let vars = [
        "title",
        "description",
        "content",
        "url",
        "to",
        "channel",
        "uuid",
    ]
    .map(|k| (k.to_owned(), String::new()))
    .into();
    render(template, &vars)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn substitution_is_bounded_and_does_not_reparse_json() {
        let vars = [
            ("title".into(), "$content\n\"".into()),
            ("content".into(), "other".into()),
        ]
        .into();
        assert_eq!(
            render(&json!({"a":["$$ $title",4]}), &vars).unwrap(),
            json!({"a":["$ $content\n\"",4]})
        );
        assert!(check_outbound(&json!({"a":"$unknown"})).is_err());
        assert!(
            render(
                &json!(["$body", "$body"]),
                &[("body".into(), "x".repeat(65537))].into()
            )
            .is_err()
        );
    }
}
