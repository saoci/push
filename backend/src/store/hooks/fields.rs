//! A bounded subset of GJSON. One array projection per field, no scripts or regexes.
use crate::{Error, Result, invalid};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{borrow::Cow, cmp::Ordering};

#[derive(Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Field {
    Path(String),
    Options {
        path: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        optional: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        literal: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        default: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        join: Option<String>,
    },
}

fn bad() -> Error {
    invalid("请检查字段路径、数组条件和下标，字符串条件值需使用双引号")
}

impl Field {
    fn path(&self) -> Result<Path<'_>> {
        let path = match self {
            Self::Path(path) => path,
            Self::Options {
                path,
                default,
                join,
                ..
            } => {
                if default.as_ref().is_some_and(|v| v.len() > 2048)
                    || join.as_ref().is_some_and(|v| v.len() > 64)
                {
                    return Err(invalid("默认值最多 2048 字节，拼接符最多 64 字节"));
                }
                path
            }
        };
        Path::parse(path)
    }

    pub fn validate(&self) -> Result<()> {
        self.path().map(|_| ())
    }

    pub fn extract(&self, doc: &Value, budget: &mut usize) -> Result<String> {
        let missing = || invalid("请求缺少提取规则指定的字段，或字段类型不匹配");
        let literal = matches!(self, Self::Options { literal: true, .. });
        let selected = self.path()?.read(doc, budget, literal)?;
        if let Self::Options {
            optional,
            default,
            join,
            ..
        } = self
        {
            if selected.as_deref().is_none_or(Value::is_null) {
                if let Some(value) = default {
                    return Ok(value.clone());
                }
                if *optional {
                    return Ok(String::new());
                }
            }
            if let Some(glue) = join {
                let array = selected
                    .as_deref()
                    .and_then(Value::as_array)
                    .ok_or_else(missing)?;
                let mut output = String::new();
                for (index, value) in array.iter().enumerate() {
                    if index != 0 {
                        output.push_str(glue);
                    }
                    output.push_str(&text(value));
                    if output.len() > 131072 {
                        return Err(invalid("提取结果过大"));
                    }
                }
                return Ok(output);
            }
        }
        Ok(text(selected.as_deref().ok_or_else(missing)?).into_owned())
    }
}

fn text(v: &Value) -> Cow<'_, str> {
    v.as_str()
        .map(Cow::Borrowed)
        .unwrap_or_else(|| Cow::Owned(v.to_string()))
}

enum Path<'a> {
    Pointer(&'a str),
    Simple(Vec<&'a str>),
    Array {
        head: Vec<&'a str>,
        filter: Option<Filter<'a>>,
        all: bool,
        tail: Vec<&'a str>,
    },
}

// Parse only ordinary key and index steps. Literal punctuation in keys can
// always be addressed with a JSON Pointer.
fn steps(path: &str) -> Result<Vec<&str>> {
    let mut parts = Vec::new();
    for (i, part) in path.split('.').enumerate() {
        let mut chunks = part.split('[');
        let name = chunks.next().ok_or_else(bad)?;
        if name == "#"
            || name.starts_with("#(")
            || name.contains(']')
            || (name.is_empty() && !(i == 0 && part.starts_with('[')))
        {
            return Err(bad());
        }
        if !name.is_empty() {
            parts.push(name);
        }
        for chunk in chunks {
            let index = chunk.strip_suffix(']').ok_or_else(bad)?;
            if !index.bytes().all(|b| b.is_ascii_digit()) || index.parse::<usize>().is_err() {
                return Err(bad());
            }
            parts.push(index);
        }
    }
    Ok(parts)
}

impl<'a> Path<'a> {
    fn parse(path: &'a str) -> Result<Self> {
        if path.is_empty() || path.len() > 256 {
            return Err(bad());
        }
        if path.starts_with('/') {
            if path.split('~').skip(1).any(|s| !s.starts_with(['0', '1'])) {
                return Err(bad());
            }
            return Ok(Self::Pointer(path));
        }
        if path == "$" {
            return Ok(Self::Simple(vec![]));
        }
        let path = path.strip_prefix("$.").unwrap_or(path);
        let mut start = 0;
        for part in path.split('.') {
            if part == "#" || part.starts_with("#(") || part.starts_with("#[") {
                let head = if start == 0 {
                    vec![]
                } else {
                    steps(&path[..start - 1])?
                };
                let rest = &path[start + 1..];
                let (filter, all, rest) = if let Some(expr) = rest.strip_prefix('(') {
                    let (body, suffix) = close_filter(expr)?;
                    (
                        Some(Filter::parse(body, 0)?),
                        suffix.starts_with('#'),
                        suffix.strip_prefix('#').unwrap_or(suffix),
                    )
                } else {
                    (None, true, rest)
                };
                let tail = if rest.is_empty() {
                    vec![]
                } else if rest.starts_with('[') {
                    steps(rest)?
                } else {
                    steps(rest.strip_prefix('.').ok_or_else(bad)?)?
                };
                return Ok(Self::Array {
                    head,
                    filter,
                    all,
                    tail,
                });
            }
            start += part.len() + 1;
        }
        Ok(Self::Simple(steps(path)?))
    }

    fn read<'v>(
        &self,
        doc: &'v Value,
        budget: &mut usize,
        literal: bool,
    ) -> Result<Option<Cow<'v, Value>>> {
        match self {
            Self::Pointer(path) => Ok(doc.pointer(path).map(Cow::Borrowed)),
            Self::Simple(path) => Ok(lookup(doc, path, budget, literal)?.map(Cow::Borrowed)),
            Self::Array {
                head,
                filter,
                all,
                tail,
            } => {
                let Some(items) = lookup(doc, head, budget, literal)?.and_then(Value::as_array)
                else {
                    return Ok(None);
                };
                if filter.is_none() && tail.is_empty() {
                    return Ok(Some(Cow::Owned(items.len().into())));
                }
                let mut result = vec![];
                for item in items {
                    if let Some(filter) = filter
                        && !filter.matches(item, budget)?
                    {
                        continue;
                    }
                    let Some(value) = lookup(item, tail, budget, literal)? else {
                        return Ok(None);
                    };
                    if !*all {
                        return Ok(Some(Cow::Borrowed(value)));
                    }
                    result.push(value.clone());
                }
                Ok(all.then_some(Cow::Owned(Value::Array(result))))
            }
        }
    }
}

fn close_filter(expr: &str) -> Result<(&str, &str)> {
    let mut depth = 0;
    let mut quoted = false;
    let mut chars = expr.char_indices();
    while let Some((index, c)) = chars.next() {
        match c {
            '\\' if quoted => {
                chars.next();
            }
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted && depth == 0 => return Ok((&expr[..index], &expr[index + 1..])),
            ')' if !quoted => depth -= 1,
            _ => (),
        }
    }
    Err(bad())
}

struct Filter<'a> {
    key: Vec<&'a str>,
    test: Test<'a>,
}
enum Test<'a> {
    Any(Box<Filter<'a>>),
    Compare(&'a str, Value),
}

impl<'a> Filter<'a> {
    fn parse(expr: &'a str, depth: usize) -> Result<Self> {
        if depth > 4 {
            return Err(bad());
        }
        let (path, test) =
            expr.split_at(expr.find(['#', '=', '!', '<', '>', '%']).ok_or_else(bad)?);
        let path = path.trim();
        if let Some(inner) = test.strip_prefix("#(").and_then(|s| s.strip_suffix(')')) {
            let key = if path.is_empty() {
                vec![]
            } else {
                steps(path.strip_suffix('.').ok_or_else(bad)?)?
            };
            return Ok(Self {
                key,
                test: Test::Any(Box::new(Self::parse(inner, depth + 1)?)),
            });
        }
        let op = ["==", "!=", "<=", ">=", "!%", "<", ">", "%"]
            .into_iter()
            .find(|op| test.starts_with(op))
            .ok_or_else(bad)?;
        let rhs: Value = serde_json::from_str(&test[op.len()..]).map_err(|_| bad())?;
        if rhs.is_object()
            || rhs.is_array()
            || (op.ends_with('%') && !rhs.is_string())
            || (matches!(op, "<" | "<=" | ">" | ">=") && !rhs.is_string() && !rhs.is_number())
        {
            return Err(bad());
        }
        Ok(Self {
            key: if path.is_empty() {
                vec![]
            } else {
                steps(path)?
            },
            test: Test::Compare(op, rhs),
        })
    }

    fn matches(&self, item: &Value, budget: &mut usize) -> Result<bool> {
        let Some(lhs) = lookup(item, &self.key, budget, false)? else {
            return Ok(false);
        };
        match &self.test {
            Test::Any(filter) => {
                if let Some(items) = lhs.as_array() {
                    for item in items {
                        if filter.matches(item, budget)? {
                            return Ok(true);
                        }
                    }
                }
                Ok(false)
            }
            Test::Compare(op, rhs) if op.ends_with('%') => {
                let (Some(value), Some(pattern)) = (lhs.as_str(), rhs.as_str()) else {
                    return Ok(false);
                };
                Ok(glob(pattern, value, budget)? == (*op == "%"))
            }
            Test::Compare(op, rhs) => {
                let order = compare(lhs, rhs);
                Ok(match *op {
                    "==" => order == Some(Ordering::Equal),
                    "!=" => order != Some(Ordering::Equal),
                    "<=" => order.is_some_and(Ordering::is_le),
                    ">=" => order.is_some_and(Ordering::is_ge),
                    "<" => order.is_some_and(Ordering::is_lt),
                    ">" => order.is_some_and(Ordering::is_gt),
                    _ => false,
                })
            }
        }
    }
}

fn compare(a: &Value, b: &Value) -> Option<Ordering> {
    if let (Some(a), Some(b)) = (a.as_str(), b.as_str()) {
        return Some(a.cmp(b));
    }
    if a.is_number() && b.is_number() {
        // Preserve exact integer IDs above 2^53.
        let integer = |n: &Value| {
            n.as_i64()
                .map(i128::from)
                .or_else(|| n.as_u64().map(i128::from))
        };
        if let (Some(a), Some(b)) = (integer(a), integer(b)) {
            return Some(a.cmp(&b));
        }
        return a.as_f64()?.partial_cmp(&b.as_f64()?);
    }
    (a == b).then_some(Ordering::Equal)
}

fn lookup<'v>(
    mut value: &'v Value,
    path: &[&str],
    budget: &mut usize,
    literal: bool,
) -> Result<Option<&'v Value>> {
    for &part in path {
        let next = if value.is_array() {
            part.parse::<usize>().ok().and_then(|i| value.get(i))
        } else if let Some(exact) = value.get(part) {
            // A key containing a literal wildcard could have been saved before v3.
            Some(exact)
        } else if !literal
            && part.contains(['*', '?'])
            && let Some(map) = value.as_object()
        {
            let mut found = None;
            for (key, val) in map {
                if glob(part, key, budget)? {
                    found = Some(val);
                    break;
                }
            }
            found
        } else {
            None
        };
        let Some(next) = next else { return Ok(None) };
        value = next;
    }
    Ok(Some(value))
}

// Match Unicode scalars, keeping only the most recent '*' as a backtrack point.
// All fields of one event share a finite step budget.
fn glob(mut pattern: &str, mut value: &str, budget: &mut usize) -> Result<bool> {
    let mut star = None;
    while let Some(ch) = value.chars().next() {
        *budget = budget
            .checked_sub(1)
            .ok_or_else(|| invalid("通配符匹配过于复杂"))?;
        if let Some(rest) = pattern.strip_prefix('*') {
            pattern = rest;
            star = Some((rest, value));
        } else if let Some(rest) = pattern
            .strip_prefix('?')
            .or_else(|| pattern.strip_prefix(ch))
        {
            pattern = rest;
            value = &value[ch.len_utf8()..];
        } else if let Some((rest, matched)) = star {
            let Some(first) = matched.chars().next() else {
                return Ok(false);
            };
            value = &matched[first.len_utf8()..];
            pattern = rest;
            star = Some((rest, value));
        } else {
            return Ok(false);
        }
    }
    Ok(pattern.trim_matches('*').is_empty())
}
