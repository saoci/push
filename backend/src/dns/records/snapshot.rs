use super::*;
use ring::digest;
use std::{borrow::Cow, hash::Hash};

pub(super) fn data(row: &Record) -> Cow<'_, str> {
    validate::value(&row.kind, &row.value).unwrap_or(Cow::Borrowed(&row.value))
}

#[derive(Eq, PartialEq, Hash, Serialize)]
struct Visible<'a> {
    name: &'a str,
    kind: &'a str,
    line: &'a str,
    value: Cow<'a, str>,
    priority: Option<u16>,
    weight: Option<u32>,
    ttl: u32,
    enabled: bool,
    proxied: bool,
    remark: &'a str,
    readonly: bool,
}

fn visible(row: &Record) -> Visible<'_> {
    Visible {
        name: &row.name,
        kind: &row.kind,
        line: &row.line,
        value: data(row),
        priority: row.priority,
        weight: row.weight,
        ttl: row.ttl,
        enabled: row.enabled,
        proxied: row.proxied,
        remark: &row.remark,
        readonly: row.readonly,
    }
}

pub(super) fn same(a: &Record, b: &Record) -> bool {
    visible(a) == visible(b)
}

/// Include opaque IDs so a deleted and re-created target invalidates old
/// forms. Exclude response order, timestamps, wire spelling and private meta.
pub fn version(
    account_id: i64,
    account_revision: i64,
    zone_id: i64,
    zone_name: &str,
    listing: &Listing,
) -> String {
    let mut hash = digest::Context::new(&digest::SHA256);
    for id in [account_id, account_revision, zone_id] {
        hash.update(&id.to_be_bytes());
    }
    // Providers may reuse a zone ID after a rename, even for empty zones.
    hash.update(&serde_json::to_vec(zone_name).unwrap());
    // A remote panel can rebind an existing domain to a different account
    // or provider while the browser still holds the old version.
    if let Some(binding) = listing.meta.get("binding") {
        hash.update(&serde_json::to_vec(binding).unwrap());
    }
    let mut rows: Vec<_> = listing.records.iter().collect();
    rows.sort_unstable_by_key(|row| &row.id);
    for row in rows {
        hash.update(&serde_json::to_vec(&(&row.id, visible(row))).unwrap());
    }
    hex::encode(hash.finish())
}

// PowerDNS can advance the SOA serial on any API update. Ignore only that
// field during write confirmation and change reporting. The version used
// for optimistic concurrency still covers the actual SOA content.
fn readback<'a>(provider: &str, row: &'a Record) -> Visible<'a> {
    let mut value = visible(row);
    if provider == "powerdns" && row.readonly && row.name == "@" && row.kind == "SOA" {
        let mut fields: Vec<_> = row.value.split_ascii_whitespace().collect();
        if fields.len() == 7 && fields[2..].iter().all(|s| s.parse::<u32>().is_ok()) {
            fields[2] = "*";
            value.value = Cow::Owned(fields.join(" "));
        }
    }
    value
}

/// Vendors can reassign IDs when a set is replaced. Require the exact expected
/// multiset of values, so losing a sibling or changing its TTL fails readback.
pub fn confirmed(provider: &str, prior: &Listing, updated: &Listing, edit: &Edit) -> bool {
    let old = edit.before.as_ref();
    let new = edit.after.as_ref();
    if prior.meta.get("binding") != updated.meta.get("binding")
        || old.is_none() && new.is_none()
        || prior.records.len() + usize::from(new.is_some())
            != updated.records.len() + usize::from(old.is_some())
    {
        return false;
    }
    let mut siblings = HashMap::with_capacity(prior.records.len());
    let mut found = false;
    for row in &prior.records {
        if let Some(old) = old
            && row.id == old.id
        {
            if found || !same(old, row) {
                return false;
            }
            found = true;
        } else {
            *siblings.entry(readback(provider, row)).or_insert(0usize) += 1;
        }
    }
    if found != old.is_some() {
        return false;
    }
    let mut expected = new.map(visible);
    for row in &updated.records {
        let actual = readback(provider, row);
        // A retained ID must still point to the intended target. Otherwise a
        // different member of a set could have been changed in its place.
        if old.is_some_and(|r| r.id == row.id) && expected.as_ref() != Some(&actual) {
            return false;
        }
        if let Some(count) = siblings.get_mut(&actual)
            && *count > 0
        {
            *count -= 1;
            continue;
        }
        let Some(mut target) = expected.take() else {
            return false;
        };
        if old.is_none()
            && target.weight.is_none()
            && actual.weight == Some(1)
            && matches!(provider, "bt" | "huawei")
        {
            target.weight = Some(1);
        }
        if actual != target {
            return false;
        }
    }
    expected.is_none() && siblings.values().all(|n| *n == 0)
}

// Pair unmatched rows by progressively weaker keys. Only the exact match
// stage may pair a duplicate key. Avoid inventing an update when multiple
// values in a record set have changed and the provider reassigned their IDs.
fn pair<'a, K: Eq + Hash>(
    old: &'a [Record],
    new: &'a [Record],
    paired: &mut [Option<usize>],
    used: &mut [bool],
    exact: bool,
    key: impl Fn(&'a Record) -> K,
) {
    let mut candidates: HashMap<_, Vec<usize>> = HashMap::new();
    for (j, row) in new.iter().enumerate().rev() {
        if !used[j] {
            candidates.entry(key(row)).or_default().push(j);
        }
    }
    if !exact {
        let mut seen = HashSet::new();
        for (i, row) in old.iter().enumerate() {
            if paired[i].is_none() && !seen.insert(key(row)) {
                candidates.remove(&key(row));
            }
        }
    }
    for (i, row) in old.iter().enumerate() {
        if paired[i].is_none()
            && let Some(indices) = candidates.get_mut(&key(row))
            && (exact || indices.len() == 1)
            && let Some(j) = indices.pop()
        {
            paired[i] = Some(j);
            used[j] = true;
        }
    }
}

pub fn diff(provider: &str, old: &[Record], new: &[Record]) -> Vec<Edit> {
    let mut paired = vec![None; old.len()];
    let mut used = vec![false; new.len()];
    pair(old, new, &mut paired, &mut used, true, |r| {
        readback(provider, r)
    });
    if paired.iter().all(Option::is_some) && old.len() == new.len() {
        return Vec::new();
    }
    pair(old, new, &mut paired, &mut used, false, |r| &r.id);
    pair(old, new, &mut paired, &mut used, false, |r| {
        (&r.name, &r.kind, &r.line, r.priority, data(r))
    });
    pair(old, new, &mut paired, &mut used, false, |r| {
        (&r.name, &r.kind, &r.line)
    });
    let mut changes = Vec::new();
    for (before, index) in old.iter().zip(paired) {
        let after = index.map(|i| &new[i]);
        if !after.is_some_and(|r| readback(provider, before) == readback(provider, r)) {
            changes.push(Edit {
                before: Some(before.clone()),
                after: after.cloned(),
            });
        }
    }
    for (row, used) in new.iter().zip(used) {
        if !used {
            changes.push(Edit {
                before: None,
                after: Some(row.clone()),
            });
        }
    }
    changes
}

fn verification(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    lower
        .split('.')
        .any(|label| label.starts_with('_') || label.len() >= 20)
        || [
            "acme",
            "challenge",
            "validat",
            "verify",
            "verification",
            "domaincontrol",
            "domainkey",
            "dkim",
            "token",
            "dnsauth",
        ]
        .iter()
        .any(|word| lower.contains(word))
}

/// Audit and delivery payloads contain neither opaque provider IDs nor
/// credentials, comments, verification tokens or unrecognized wire formats.
pub fn redacted(r: &Record) -> Record {
    let reveal = match r.kind.as_str() {
        "A" => r.value.parse::<std::net::Ipv4Addr>().is_ok(),
        "AAAA" => r.value.parse::<std::net::Ipv6Addr>().is_ok(),
        "MX" | "NS" | "CNAME" | "ALIAS" | "ANAME" | "DNAME" | "PTR" => {
            !verification(&r.name)
                && !verification(&r.value)
                && validate::value(&r.kind, &r.value).is_ok()
        }
        "SRV" => !verification(&r.value) && validate::value("SRV", &r.value).is_ok(),
        _ => false,
    };
    Record {
        id: String::new(),
        meta: Default::default(),
        value: if reveal {
            r.value.clone()
        } else {
            "已隐藏".into()
        },
        remark: if r.remark.is_empty() {
            String::new()
        } else {
            "已隐藏".into()
        },
        ..r.clone()
    }
}
