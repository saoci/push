//! Validate the whole operation list against a fresh, complete DNS snapshot.
//! Only the provider supplies identifiers, mutability and opaque wire metadata.
use super::*;
use crate::{Error, Result, invalid};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

mod snapshot;
mod validate;

pub use snapshot::{confirmed, diff, redacted, version};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mutation {
    pub version: String,
    pub changes: Vec<Operation>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub enum Operation {
    Create { record: Record },
    Update { record: Record },
    Delete { id: String },
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
pub struct Edit {
    pub before: Option<Record>,
    pub after: Option<Record>,
}

impl Edit {
    pub fn change(&self) -> Change<'_> {
        match (&self.before, &self.after) {
            (Some(before), Some(after)) => Change::Update { before, after },
            (Some(old), None) => Change::Delete(old),
            (None, Some(new)) => Change::Create(new),
            (None, None) => unreachable!("an edit must have at least one side"),
        }
    }
}

fn stale() -> Error {
    Error(StatusCode::CONFLICT, "远端解析记录已变化，请刷新后重试")
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 1024 && id.trim() == id && !id.chars().any(char::is_control)
}

fn default_line(list: &Listing) -> &str {
    list.lines.first().map_or("", |line| &line.id)
}

fn weight(spec: &Spec, value: Option<u32>) -> Option<u32> {
    // DNSPod uses zero to clear a weight. On EdgeOne, zero is an explicit
    // instruction to stop resolving this row and must survive a round trip.
    match (spec.key, value) {
        ("dnspod" | "goedge", Some(0)) => None,
        _ => value,
    }
}

fn protected(spec: &Spec, r: &Record) -> bool {
    r.readonly
        || !spec.types.contains(&r.kind.as_str())
        || r.kind == "SOA"
        || r.name == "@" && matches!(r.kind.as_str(), "NS" | "DS")
}

/// Normalize presentation only. The untouched RDATA and adapter metadata are
/// needed to re-emit siblings during zone or record-set writes.
pub fn prepare(spec: &Spec, listing: &mut Listing) -> DnsResult<()> {
    if listing.records.len() > MAX_ITEMS || listing.lines.len() > MAX_ITEMS {
        return Err(TOO_MANY);
    }
    let mut lines = HashSet::new();
    for line in &listing.lines {
        if !line.id.is_empty() && !valid_id(&line.id) || !lines.insert(&line.id) {
            return Err(BAD_REPLY);
        }
    }
    let default = default_line(listing).to_owned();
    let mut ids = HashSet::with_capacity(listing.records.len());
    for r in &mut listing.records {
        if !valid_id(&r.id)
            || !ids.insert(&r.id)
            || r.kind.trim().is_empty()
            || r.kind.chars().any(char::is_control)
            || !r.line.is_empty() && !valid_id(&r.line)
        {
            return Err(BAD_REPLY);
        }
        r.kind.make_ascii_uppercase();
        if r.line.is_empty() {
            r.line.clone_from(&default);
        }
        r.weight = weight(spec, r.weight);
        match validate::owner(&r.name) {
            Ok(name) => r.name = name,
            Err(_) => r.readonly = true,
        }
        r.readonly |= protected(spec, r)
            || r.ttl == 0 && !spec.auto_ttl
            || spec.auto_ttl && spec.min_ttl == 0 && r.ttl != 0
            || (r.kind == "MX") != r.priority.is_some()
            || validate::bounds(r).is_err()
            || validate::value(&r.kind, &r.value).is_err();
    }
    Ok(())
}

fn normalize(
    spec: &Spec,
    zone: &Zone,
    current: &Listing,
    old: Option<&Record>,
    input: &Record,
) -> Result<Record> {
    let mut r = input.clone();
    r.id = old.map_or_else(String::new, |row| row.id.clone());
    r.meta = old.map_or_else(Default::default, |row| row.meta.clone());
    r.kind = r.kind.trim().to_ascii_uppercase();
    r.name = validate::owner(input.name.trim())?;
    if protected(spec, &r) {
        return Err(invalid("此解析记录或记录类型仅支持查看"));
    }
    if zone.fqdn(&r.name).len() > 253 {
        return Err(invalid("主机记录和域名合计不能超过 253 字节"));
    }
    if r.line.is_empty() {
        r.line = default_line(current).into();
    }
    if !old.is_some_and(|row| row.line == r.line)
        && !current.lines.iter().any(|line| line.id == r.line)
        && !(current.lines.is_empty() && r.line.is_empty())
    {
        return Err(invalid("请选择当前域名可用的解析线路"));
    }
    r.weight = weight(spec, r.weight);
    if r.proxied {
        match spec.key {
            "aliyunesa" if old.is_some_and(|o| o.proxied) => {
                if old.is_some_and(|o| o.ttl != r.ttl) {
                    return Err(invalid("ESA 已代理的记录不能直接修改 TTL"));
                }
            }
            "cloudflare" | "aliyunesa" => r.ttl = 0,
            _ => (),
        }
    }
    validate::bounds(&r)?;
    if (r.kind == "MX") != r.priority.is_some() {
        return Err(invalid("仅 MX 记录必须填写优先级"));
    }
    let value = validate::value(&r.kind, &r.value)?;
    // Keep the provider spelling of unchanged values, especially for a
    // status-only edit. Canonicalization must never rewrite TXT content.
    if let Some(old) = old
        && r.kind == old.kind
        && value == snapshot::data(old)
    {
        r.value.clone_from(&old.value);
    } else {
        r.value = value.into_owned();
    }
    if let Some(old) = old {
        if &r == old {
            return Err(invalid("解析记录没有变化"));
        }
        if r.enabled != old.enabled {
            let mut expected = old.clone();
            expected.enabled = r.enabled;
            if r != expected {
                return Err(invalid("启停解析记录时不能同时修改其他字段"));
            }
            validate::status(spec, current)?;
            return Ok(r);
        }
    } else if !r.enabled {
        return Err(invalid("新增解析记录必须启用"));
    }
    validate::options(spec, zone, current, old, &r)?;
    Ok(r)
}

pub fn plan(spec: &Spec, zone: &Zone, current: &Listing, ops: &[Operation]) -> Result<Vec<Edit>> {
    if !(1..=50).contains(&ops.len()) {
        return Err(invalid("每次应提交 1 至 50 项解析变更"));
    }
    if current.records.len() > MAX_ITEMS {
        return Err(stale());
    }
    let mut ids = HashMap::with_capacity(current.records.len());
    for row in &current.records {
        if !valid_id(&row.id) || ids.insert(&row.id, row).is_some() {
            return Err(stale());
        }
    }
    let mut used = HashSet::new();
    let mut edits = Vec::with_capacity(ops.len());
    for op in ops {
        let before = match op {
            Operation::Create { record } => {
                if !record.id.is_empty() {
                    return Err(invalid("新增解析记录不能指定记录 ID"));
                }
                None
            }
            Operation::Delete { id }
            | Operation::Update {
                record: Record { id, .. },
            } => {
                if !valid_id(id) || !used.insert(id) {
                    return Err(invalid("记录 ID 无效或同一记录被重复修改"));
                }
                let old = *ids.get(id).ok_or_else(stale)?;
                if protected(spec, old) {
                    return Err(invalid("所选解析记录仅支持查看"));
                }
                Some(old)
            }
        };
        let after = match op {
            Operation::Create { record } | Operation::Update { record } => {
                Some(normalize(spec, zone, current, before, record)?)
            }
            Operation::Delete { .. } => None,
        };
        edits.push(Edit {
            before: before.cloned(),
            after,
        });
    }
    validate::sequence(spec, current, &edits)?;
    Ok(edits)
}

/// A prior successful edit may have replaced a whole record set. Rebind the
/// target to the live row, never to a browser ID or to an inferred lookalike.
pub fn for_live<'a>(planned: &'a Edit, live: &'a Listing) -> Result<Change<'a>> {
    let Some(old) = &planned.before else {
        return Ok(Change::Create(planned.after.as_ref().ok_or_else(stale)?));
    };
    let mut matches = live.records.iter().filter(|r| r.id == old.id);
    let before = matches.next().ok_or_else(stale)?;
    if before.readonly || matches.next().is_some() || !snapshot::same(before, old) {
        return Err(stale());
    }
    match &planned.after {
        Some(after) if after.id == before.id => Ok(Change::Update { before, after }),
        Some(_) => Err(stale()),
        None => Ok(Change::Delete(before)),
    }
}

#[cfg(test)]
mod tests;
