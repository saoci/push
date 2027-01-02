//! Adapters where a single UI row can belong to a larger write unit. Derive
//! every replacement from a complete remote listing, never from UI rows alone.
use super::*;
use std::collections::BTreeMap;

mod aws;
mod dynadot;
mod huawei;
mod powerdns;
mod qingcloud;
mod spaceship;
mod structured;
mod technitium;

pub(super) fn register(out: &mut Vec<Box<dyn Provider>>) {
    out.push(Box::new(aws::Route53));
    out.push(Box::new(dynadot::Dynadot));
    out.push(Box::new(huawei::Huawei));
    out.push(Box::new(powerdns::PowerDns));
    out.push(Box::new(qingcloud::QingCloud));
    out.push(Box::new(spaceship::Spaceship));
    out.push(Box::new(technitium::Technitium));
}

const STALE: DnsError = DnsError::Invalid("记录集已变化，请刷新后重试");
const SHARED: DnsError =
    DnsError::Invalid("更改会影响其他解析记录，请保持共享 TTL、备注及属性不变");
const UNSUPPORTED: DnsError = DnsError::Invalid("此记录类型或高级配置仅支持查看");
const DUPLICATE: DnsError = DnsError::Invalid("已存在相同解析记录");
const INVALID_VALUE: DnsError = DnsError::Invalid("解析记录格式无效");

fn string(v: &Value) -> DnsResult<&str> {
    v.as_str().filter(|s| !s.is_empty()).ok_or(BAD_REPLY)
}

fn listing(v: &Value) -> DnsResult<&[Value]> {
    let rows = v.as_array().ok_or(BAD_REPLY)?;
    if rows.len() > MAX_ITEMS {
        return Err(TOO_MANY);
    }
    Ok(rows)
}

/// Never derive a replacement from a partial snapshot. All offset-based APIs
/// used here return an authoritative total including the current page.
async fn pages<F: Future<Output = DnsResult<Value>> + Send>(
    key: &str,
    count: &str,
    fetch: impl Fn(usize) -> F + Send,
) -> DnsResult<Vec<Value>> {
    let mut items = Vec::new();
    let mut expected = None;
    for _ in 0..MAX_PAGES {
        let mut page = fetch(items.len()).await?;
        let total = page.pointer(count).and_then(number).ok_or(BAD_REPLY)? as usize;
        if total > MAX_ITEMS {
            return Err(TOO_MANY);
        }
        if expected
            .replace(total)
            .is_some_and(|previous| previous != total)
        {
            return Err(STALE);
        }
        let chunk = page
            .get_mut(key)
            .and_then(Value::as_array_mut)
            .ok_or(BAD_REPLY)?;
        let empty = chunk.is_empty();
        items.append(chunk);
        if items.len() == total {
            return Ok(items);
        }
        if empty || items.len() > total {
            return Err(BAD_REPLY);
        }
    }
    Err(TOO_MANY)
}

fn path_id(id: &str) -> DnsResult<&str> {
    if id.is_empty()
        || matches!(id, "." | "..")
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(BAD_REPLY);
    }
    Ok(id)
}

fn owner(zone: &Zone, fqdn: &str) -> DnsResult<String> {
    let name = zone.relative(fqdn);
    if zone
        .fqdn(&name)
        .eq_ignore_ascii_case(fqdn.trim_end_matches('.'))
    {
        Ok(name)
    } else {
        Err(BAD_REPLY)
    }
}

fn same_set(r: &Record, other: &Record) -> bool {
    r.name.eq_ignore_ascii_case(&other.name) && r.kind == other.kind && r.line == other.line
}

fn same_data(r: &Record, other: &Record) -> bool {
    r.value == other.value && r.priority == other.priority
}

fn parts(change: Change<'_>) -> (Option<&Record>, Option<&Record>) {
    match change {
        Change::Create(r) => (None, Some(r)),
        Change::Update { before, after } => (Some(before), Some(after)),
        Change::Delete(r) => (Some(r), None),
    }
}

/// A rename can affect two sets. Platforms that don't support atomic moves
/// must reject them before sending any request.
struct SetEdit<'a> {
    key: &'a Record,
    original: Vec<&'a Record>,
    retained: Vec<&'a Record>,
    insert: Option<&'a Record>,
}

fn plan<'a>(current: &'a Listing, change: Change<'a>) -> DnsResult<Vec<SetEdit<'a>>> {
    let (before, after) = parts(change);
    let mut keys = vec![before.or(after).unwrap()];
    if let Some(add) = after
        && !same_set(keys[0], add)
    {
        keys.push(add);
    }
    let mut edits = Vec::new();
    for key in keys {
        let original: Vec<_> = current
            .records
            .iter()
            .filter(|r| same_set(key, r))
            .collect();
        let mut retained = original.clone();
        if original.iter().any(|r| r.readonly) {
            return Err(UNSUPPORTED);
        }
        if let Some(old) = before.filter(|r| same_set(key, r)) {
            let index = retained.iter().position(|r| *r == old).ok_or(STALE)?;
            retained.remove(index);
        }
        let insert = after.filter(|r| same_set(key, r));
        if let Some(new) = insert {
            if retained.iter().any(|r| same_data(r, new)) {
                return Err(DUPLICATE);
            }
            if retained
                .iter()
                .any(|r| r.ttl != new.ttl || r.remark != new.remark)
            {
                return Err(SHARED);
            }
        }
        edits.push(SetEdit {
            key,
            original,
            retained,
            insert,
        });
    }
    Ok(edits)
}

fn fqdn_value(value: &str) -> &str {
    if value == "." {
        value
    } else {
        value.trim_end_matches('.')
    }
}

fn split_srv(value: &str) -> DnsResult<(u16, u16, u16, &str)> {
    let mut fields = value.split_whitespace();
    let mut next = || {
        fields
            .next()
            .and_then(|s| s.parse().ok())
            .ok_or(INVALID_VALUE)
    };
    let priority = next()?;
    let weight = next()?;
    let port = next()?;
    let target = fields.next().ok_or(INVALID_VALUE)?;
    if fields.next().is_some() {
        return Err(INVALID_VALUE);
    }
    Ok((priority, weight, port, fqdn_value(target)))
}

fn split_caa(value: &str) -> DnsResult<(u8, &str, &str)> {
    let (flags, rest) = value.split_once(' ').ok_or(INVALID_VALUE)?;
    let (tag, content) = rest.trim_start().split_once(' ').ok_or(INVALID_VALUE)?;
    let content = content.trim_start();
    let content = content
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(content);
    if tag.is_empty() || content.is_empty() {
        return Err(INVALID_VALUE);
    }
    Ok((flags.parse().map_err(|_| INVALID_VALUE)?, tag, content))
}

/// Present plain text in the UI. Preserve the exact raw spelling (including
/// individual TXT strings and DNS escapes) when re-emitting sibling values.
fn read_rdata(kind: &str, raw: &str) -> DnsResult<(String, Option<u16>)> {
    decode_rdata(kind, raw, TxtFormat::Decimal)
}

#[derive(Clone, Copy)]
enum TxtFormat {
    Decimal,
    PowerDns,
    Route53,
}

fn decode_rdata(kind: &str, raw: &str, format: TxtFormat) -> DnsResult<(String, Option<u16>)> {
    match kind {
        "MX" => {
            let (priority, target) = raw.split_once(char::is_whitespace).ok_or(BAD_REPLY)?;
            Ok((
                fqdn_value(target.trim()).into(),
                Some(priority.parse().map_err(|_| BAD_REPLY)?),
            ))
        }
        "NS" | "CNAME" | "PTR" | "ALIAS" => Ok((fqdn_value(raw).into(), None)),
        "SRV" => Ok((fqdn_value(raw).into(), None)),
        "TXT" if raw.starts_with('"') => {
            let radix = match format {
                TxtFormat::Decimal | TxtFormat::PowerDns => 10,
                TxtFormat::Route53 => 8,
            };
            let mut bytes = raw.bytes().peekable();
            let mut out = Vec::with_capacity(raw.len());
            while let Some(first) = bytes.next() {
                if first.is_ascii_whitespace() {
                    continue;
                }
                if first != b'"' {
                    return Err(BAD_REPLY);
                }
                loop {
                    match bytes.next().ok_or(BAD_REPLY)? {
                        b'"' => break,
                        b'\\' => {
                            let b = bytes.next().ok_or(BAD_REPLY)?;
                            if b.is_ascii_digit() {
                                let digits = [
                                    b,
                                    bytes.next().ok_or(BAD_REPLY)?,
                                    bytes.next().ok_or(BAD_REPLY)?,
                                ];
                                out.push(
                                    std::str::from_utf8(&digits)
                                        .ok()
                                        .and_then(|s| u8::from_str_radix(s, radix).ok())
                                        .ok_or(BAD_REPLY)?,
                                );
                            } else {
                                out.push(b);
                            }
                        }
                        b => out.push(b),
                    }
                }
            }
            Ok((String::from_utf8(out).map_err(|_| BAD_REPLY)?, None))
        }
        _ => Ok((raw.into(), None)),
    }
}

fn rdata(r: &Record) -> DnsResult<String> {
    encode_rdata(r, TxtFormat::Decimal)
}

fn encode_rdata(r: &Record, format: TxtFormat) -> DnsResult<String> {
    let absolute = |s: &str| format!("{}.", s.trim_end_matches('.'));
    Ok(match r.kind.as_str() {
        "MX" => format!(
            "{} {}",
            r.priority.ok_or(INVALID_VALUE)?,
            absolute(&r.value)
        ),
        "CNAME" | "NS" | "PTR" | "ALIAS" => absolute(&r.value),
        "SRV" => {
            let (priority, weight, port, target) = split_srv(&r.value)?;
            format!("{priority} {weight} {port} {}", absolute(target))
        }
        "TXT" => {
            let mut s = String::from("\"");
            let mut count = 0;
            for ch in r.value.chars() {
                if count + ch.len_utf8() > 255 {
                    s.push_str("\" \"");
                    count = 0;
                }
                if !matches!(format, TxtFormat::Decimal)
                    && (!ch.is_ascii() || ch.is_ascii_control())
                {
                    for byte in ch.encode_utf8(&mut [0; 4]).bytes() {
                        if matches!(format, TxtFormat::Route53) {
                            s.push_str(&format!("\\{byte:03o}"));
                        } else {
                            s.push_str(&format!("\\{byte:03}"));
                        }
                    }
                } else {
                    if ch == '"' || ch == '\\' {
                        s.push('\\');
                    }
                    s.push(ch);
                }
                count += ch.len_utf8();
            }
            s.push('"');
            s
        }
        _ => r.value.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn incomplete_or_changing_snapshots_cannot_be_used_for_writes() {
        let changed = pages("items", "/total", |offset| async move {
            Ok(json!({"total":2+offset,"items":[offset]}))
        })
        .await;
        assert_eq!(changed, Err(STALE));
        let partial = pages("items", "/total", |_| async {
            Ok(json!({"total":"3","items":[]}))
        })
        .await;
        assert_eq!(partial, Err(BAD_REPLY));
        let huge = pages("items", "/total", |_| async {
            Ok(json!({"total":MAX_ITEMS+1,"items":[0]}))
        })
        .await;
        assert_eq!(huge, Err(TOO_MANY));
    }

    #[test]
    fn quoted_txt_with_escapes_and_multiple_chunks_round_trips() {
        let txt = Record {
            kind: "TXT".into(),
            value: format!("a\\ \"{}", "测试".repeat(60)),
            ..Record::default()
        };
        let value = rdata(&txt).unwrap();
        assert!(value.contains("\" \""));
        assert_eq!(read_rdata("TXT", &value).unwrap().0, txt.value);
        assert_eq!(
            read_rdata("TXT", r#""abc\032def" "!" "#).unwrap().0,
            "abc def!"
        );
    }

    #[test]
    fn shared_set_values_and_comments_cannot_be_overwritten() {
        let mut a = Record {
            value: "192.0.2.1".into(),
            ..Record::default()
        };
        a.id = a.stable_id();
        let mut b = Record {
            value: "192.0.2.2".into(),
            ..a.clone()
        };
        b.id = b.stable_id();
        let rows = Listing {
            records: vec![a.clone(), b.clone()],
            ..Listing::default()
        };
        for edit in [
            Record {
                ttl: 300,
                ..a.clone()
            },
            Record {
                remark: "new".into(),
                ..a.clone()
            },
        ] {
            assert!(matches!(
                plan(
                    &rows,
                    Change::Update {
                        before: &a,
                        after: &edit
                    }
                ),
                Err(SHARED)
            ));
        }
        assert!(matches!(
            plan(
                &rows,
                Change::Update {
                    before: &a,
                    after: &b
                }
            ),
            Err(DUPLICATE)
        ));
    }
}
