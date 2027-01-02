use super::*;
use md5::{Digest, Md5};

mod bt;
mod cloudflare;
mod dnsla;
mod dnsmgr;
mod dynv6;
mod goedge;
mod henet;
mod namesilo;
#[cfg(test)]
mod tests;
mod west;

pub(super) fn register(out: &mut Vec<Box<dyn Provider>>) {
    out.push(Box::new(cloudflare::Cloudflare));
    out.push(Box::new(dnsla::DnsLa));
    out.push(Box::new(west::West));
    out.push(Box::new(bt::Bt));
    out.push(Box::new(namesilo::NameSilo));
    out.push(Box::new(goedge::GoEdge));
    out.push(Box::new(dnsmgr::DnsMgr));
    out.push(Box::new(dynv6::Dynv6));
    out.push(Box::new(henet::HeNet));
}

const PAGE_SIZE: usize = 100;
const TYPES: &[&str] = &["A", "AAAA", "CNAME", "MX", "TXT", "NS", "SRV", "CAA"];

// Some APIs return numeric IDs, others use strings (including integers too
// large for JS). Keep the exact identifier throughout the round trip.
fn required(value: &Value) -> DnsResult<String> {
    match value {
        Value::String(s) if !s.is_empty() => Ok(s.clone()),
        Value::Number(n) if n.is_u64() => Ok(n.to_string()),
        _ => Err(BAD_REPLY),
    }
}

fn numeric_id(id: &str) -> DnsResult<u64> {
    id.parse().ok().filter(|&id| id != 0).ok_or(BAD_REPLY)
}

fn flag(value: &Value) -> DnsResult<bool> {
    match value.as_bool() {
        Some(b) => Ok(b),
        None => match number(value) {
            Some(1) => Ok(true),
            Some(0) => Ok(false),
            _ => Err(BAD_REPLY),
        },
    }
}

fn priority(kind: &str, value: &Value) -> DnsResult<Option<u16>> {
    if kind == "MX" {
        Ok(Some(
            number(value)
                .and_then(|v| u16::try_from(v).ok())
                .ok_or(BAD_REPLY)?,
        ))
    } else {
        Ok(None)
    }
}

fn relative(name: &Value) -> DnsResult<String> {
    match name.as_str().ok_or(BAD_REPLY)? {
        "" => Ok("@".to_owned()),
        s => Ok(s.to_ascii_lowercase()),
    }
}

fn check_code(value: &Value, expected: u32) -> DnsResult<()> {
    match number(value) {
        Some(code) if code == expected => Ok(()),
        Some(401 | 403) => Err(DnsError::Auth),
        Some(_) => Err(REJECTED),
        None => Err(BAD_REPLY),
    }
}

fn array(value: &Value) -> DnsResult<&[Value]> {
    let rows = value.as_array().ok_or(BAD_REPLY)?;
    if rows.len() > MAX_ITEMS {
        return Err(TOO_MANY);
    }
    Ok(rows)
}

// Never replace a snapshot with the first page of a truncated/changed list.
// The offset is the number actually received because some APIs clamp page size.
async fn pages<T, F: Future<Output = DnsResult<(Value, u32)>> + Send>(
    fetch: impl Fn(usize, usize) -> F + Send,
    decode: impl Fn(&Value) -> DnsResult<T>,
) -> DnsResult<Vec<T>> {
    let mut values = Vec::new();
    let mut expected = None;
    for page in 1..=MAX_PAGES {
        let (rows, total) = fetch(page, values.len()).await?;
        let total = total as usize;
        if total > MAX_ITEMS {
            return Err(TOO_MANY);
        }
        if expected.replace(total).is_some_and(|n| n != total) {
            return Err(BAD_REPLY);
        }
        let rows = array(&rows)?;
        if values.len() + rows.len() > total || (rows.is_empty() && total != 0) {
            return Err(BAD_REPLY);
        }
        for row in rows {
            values.push(decode(row)?)
        }
        if values.len() == total {
            return Ok(values);
        }
    }
    Err(TOO_MANY)
}

fn page_of(mut data: Value, key: &str, count: &str) -> DnsResult<(Value, u32)> {
    let total = number(&data[count]).ok_or(BAD_REPLY)?;
    if total == 0 && data[key].is_null() {
        return Ok((json!([]), 0));
    }
    Ok((data[key].take(), total))
}

fn legacy_md5(value: &str) -> String {
    hex::encode(Md5::digest(value.as_bytes()))
}

fn srv_parts(value: &str) -> DnsResult<(u16, u16, u16, &str)> {
    let err = DnsError::Invalid("SRV 记录值应包含优先级、权重、端口和目标主机");
    let mut parts = value.split_whitespace();
    let mut num = || parts.next().and_then(|p| p.parse::<u16>().ok()).ok_or(err);
    let (priority, weight, port) = (num()?, num()?, num()?);
    let target = parts.next().ok_or(err)?;
    if parts.next().is_some() {
        return Err(err);
    }
    Ok((priority, weight, port, target))
}

fn caa_parts(value: &str) -> DnsResult<(u8, &str, &str)> {
    let err = DnsError::Invalid("CAA 记录值应包含标志、标签和内容");
    let (flags, tail) = value.trim().split_once(char::is_whitespace).ok_or(err)?;
    let (tag, target) = tail
        .trim_start()
        .split_once(char::is_whitespace)
        .ok_or(err)?;
    let target = target.trim_start();
    if target.is_empty() || !tag.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(err);
    }
    let target = if let Some(quoted) = target.strip_prefix('"') {
        quoted.strip_suffix('"').ok_or(err)?
    } else {
        target
    };
    Ok((flags.parse().map_err(|_| err)?, tag, target))
}

fn target_name(data: &str) -> String {
    if data.contains('.') && !data.ends_with('.') {
        format!("{data}.")
    } else {
        data.to_owned()
    }
}
