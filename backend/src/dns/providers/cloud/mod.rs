//! Native cloud DNS APIs. Keep the signed bytes and the transmitted bytes
//! together, and never return or persist a raw cloud error.
use super::*;
use std::collections::HashSet;

mod alibaba;
mod baidu;
mod jdcloud;
mod signing;
mod tencent;
mod volcengine;
use signing::Request;

pub(super) fn register(out: &mut Vec<Box<dyn Provider>>) {
    out.push(Box::new(alibaba::Aliyun));
    out.push(Box::new(alibaba::Esa));
    out.push(Box::new(tencent::DnsPod));
    out.push(Box::new(tencent::EdgeOne));
    out.push(Box::new(baidu::Baidu));
    out.push(Box::new(jdcloud::JdCloud));
    out.push(Box::new(volcengine::Volcengine));
}

const COMMON: &[&str] = &["A", "AAAA", "CNAME", "MX", "TXT", "NS", "SRV", "CAA"];
const PAGE_SIZE: usize = 100;

fn access_keys(label: &'static str) -> Vec<Field> {
    vec![
        Field::text("access_key_id", "AccessKey ID"),
        Field::secret("access_key_secret", label),
    ]
}

fn required(value: &Value) -> DnsResult<String> {
    let s = text(value);
    if s.trim().is_empty() {
        Err(BAD_REPLY)
    } else {
        Ok(s)
    }
}

fn segment(id: &str) -> DnsResult<String> {
    if matches!(id, "" | "." | "..") {
        return Err(BAD_REPLY);
    }
    Ok(escape(id))
}

fn numeric_id(id: &str) -> DnsResult<u64> {
    id.parse().map_err(|_| BAD_REPLY)
}

fn mx(kind: &str, raw: &Value) -> DnsResult<Option<u16>> {
    if kind == "MX" {
        Ok(Some(
            number(raw)
                .and_then(|v| v.try_into().ok())
                .ok_or(BAD_REPLY)?,
        ))
    } else {
        Ok(None)
    }
}

fn status(value: &Value) -> DnsResult<bool> {
    match value.as_str().unwrap_or("").to_ascii_lowercase().as_str() {
        "enable" | "enabled" | "running" => Ok(true),
        "disable" | "disabled" | "paused" | "stopped" => Ok(false),
        _ => Err(BAD_REPLY),
    }
}

fn zone(row: &Value, id: &str, name: &str, count: &str) -> DnsResult<Zone> {
    let mut z = Zone::new(required(&row[id])?, required(&row[name])?);
    z.count = number(&row[count]);
    Ok(z)
}

// Optional APIs (line trees, plan metadata) often require additional RAM
// permissions. Always preserve the lines we actually discovered on records.
fn listing(records: Vec<Record>, mut lines: Vec<Line>, min_ttl: Option<u32>) -> Listing {
    let mut seen = HashSet::new();
    lines.retain(|line| !line.id.is_empty() && seen.insert(line.id.clone()));
    for row in &records {
        if !row.line.is_empty() && seen.insert(row.line.clone()) {
            lines.push(Line::new(&row.line, &row.line));
        }
    }
    Listing {
        records,
        lines,
        min_ttl,
        ..Default::default()
    }
}

// PageNumber APIs start at 1. Offset APIs count entries, not pages. A
// shrinking, repeated or malformed page must never become an empty snapshot.
async fn pages<Fut: Future<Output = DnsResult<Value>> + Send>(
    rows_path: &str,
    count_path: &str,
    id: &str,
    mut fetch: impl FnMut(usize, usize) -> Fut + Send,
) -> DnsResult<Vec<Value>> {
    let mut all = Vec::new();
    let mut seen = HashSet::new();
    let mut total = None;
    for page in 1..=MAX_PAGES {
        let mut data = fetch(page, all.len()).await?;
        let n = data.pointer(count_path).and_then(number).ok_or(BAD_REPLY)? as usize;
        if n > MAX_ITEMS {
            return Err(TOO_MANY);
        }
        if total.replace(n).is_some_and(|prev| n != prev) {
            return Err(DnsError::Unknown("同步期间域名或记录数量发生变化，请刷新"));
        }
        let rows = match data.pointer_mut(rows_path) {
            None | Some(Value::Null) if n == 0 => return Ok(all),
            Some(Value::Array(rows)) => rows,
            _ => return Err(BAD_REPLY),
        };
        if rows.is_empty() && n > 0 || all.len() + rows.len() > n {
            return Err(BAD_REPLY);
        }
        for row in rows.iter() {
            if !seen.insert(required(&row[id])?) {
                return Err(BAD_REPLY);
            }
        }
        all.append(rows);
        if all.len() == n {
            return Ok(all);
        }
    }
    Err(TOO_MANY)
}

// A parse failure should not turn a malformed SRV into a record on port zero.
fn srv(value: &str) -> DnsResult<(u16, u16, u16, &str)> {
    let mut fields = value.split_whitespace();
    let invalid = DnsError::Invalid("SRV 记录需包含优先级、权重、端口和目标");
    let mut part = || {
        fields
            .next()
            .and_then(|s| s.parse::<u16>().ok())
            .ok_or(invalid)
    };
    let (priority, weight, port) = (part()?, part()?, part()?);
    let target = fields.next().ok_or(invalid)?;
    if fields.next().is_some() {
        return Err(invalid);
    }
    Ok((priority, weight, port, target))
}

fn api_error(code: &Value) -> DnsError {
    let code = text(code).to_ascii_lowercase();
    if [
        "auth",
        "permission",
        "accessdenied",
        "signature",
        "accesskey",
        "forbidden",
        "nopermission",
    ]
    .iter()
    .any(|s| code.contains(s))
    {
        DnsError::Auth
    } else if ["internal", "timeout", "serviceunavailable"]
        .iter()
        .any(|s| code.contains(s))
    {
        DnsError::Unknown("DNS 服务商暂时无法确认结果，请重新读取核对")
    } else {
        REJECTED
    }
}
#[cfg(test)]
mod tests;
