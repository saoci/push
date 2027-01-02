use super::*;
use std::{
    borrow::Cow,
    net::{Ipv4Addr, Ipv6Addr},
};

const SHARED: &str = "修改会影响共享记录，请保持同组的 TTL、备注和共享属性不变";

pub(super) fn bounds(r: &Record) -> Result<()> {
    if r.value.is_empty() || r.value.len() > 8192 {
        return Err(invalid("记录值不能为空，且不能超过 8192 字节"));
    }
    if r.remark.chars().count() > 500 {
        return Err(invalid("记录备注不能超过 500 个字符"));
    }
    if r.value.chars().any(|c| c.is_control() && c != '\t') || r.remark.contains('\0') {
        return Err(invalid("记录值或备注中含有无效字符"));
    }
    Ok(())
}

fn domain(raw: &str, allow_wildcard: bool) -> Result<String> {
    let err = || invalid("主机记录或目标域名格式无效");
    let ascii = idna::domain_to_ascii(raw).map_err(|_| err())?;
    if ascii.len() > 253 {
        return Err(err());
    }
    for (i, label) in ascii.split('.').enumerate() {
        if allow_wildcard && i == 0 && label == "*" {
            continue;
        }
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(err());
        }
    }
    Ok(ascii)
}

pub(super) fn owner(raw: &str) -> Result<String> {
    if raw == "@" {
        Ok("@".into())
    } else {
        domain(raw, true)
    }
}

fn target(raw: &str, allow_root: bool) -> Result<String> {
    if raw == "." && allow_root {
        return Ok(raw.into());
    }
    let name = domain(raw.strip_suffix('.').unwrap_or(raw), false)?;
    if name.parse::<Ipv4Addr>().is_ok() {
        return Err(invalid("记录目标应为域名"));
    }
    Ok(name)
}

fn srv(raw: &str) -> Result<String> {
    let err = || invalid("SRV 记录应包含优先级、权重、端口和目标域名");
    let mut parts = raw.split_ascii_whitespace();
    let mut num = || {
        parts
            .next()
            .and_then(|s| s.parse::<u16>().ok())
            .ok_or_else(err)
    };
    let (priority, weight, port) = (num()?, num()?, num()?);
    let host = target(parts.next().ok_or_else(err)?, true)?;
    if parts.next().is_some() {
        return Err(err());
    }
    Ok(format!("{priority} {weight} {port} {host}"))
}

fn caa(raw: &str) -> Result<String> {
    let err = || invalid("CAA 记录应包含标志、标签和双引号包裹的值");
    let (flags, rest) = raw.split_once(char::is_whitespace).ok_or_else(err)?;
    let flags = flags.parse::<u8>().map_err(|_| err())?;
    let (tag, text) = rest
        .trim_start()
        .split_once(char::is_whitespace)
        .ok_or_else(err)?;
    let quoted = text.trim_start();
    if tag.is_empty()
        || tag.len() > 15
        || !tag.bytes().all(|b| b.is_ascii_alphanumeric())
        || quoted.len() < 2
        || !quoted.starts_with('"')
        || !quoted.ends_with('"')
        || quoted[1..quoted.len() - 1].contains('"')
    {
        return Err(err());
    }
    Ok(format!("{flags} {} {quoted}", tag.to_ascii_lowercase()))
}

pub(super) fn value<'a>(kind: &str, raw: &'a str) -> Result<Cow<'a, str>> {
    let v = raw.trim();
    let text = match kind {
        "A" => v
            .parse::<Ipv4Addr>()
            .map_err(|_| invalid("A 记录需填写 IPv4 地址"))?
            .to_string(),
        "AAAA" => v
            .parse::<Ipv6Addr>()
            .map_err(|_| invalid("AAAA 记录需填写 IPv6 地址"))?
            .to_string(),
        "NS" | "CNAME" | "MX" | "PTR" | "ALIAS" | "ANAME" | "DNAME" => target(v, kind == "MX")?,
        "SRV" => srv(v)?,
        "CAA" => caa(v)?,
        _ => return Ok(Cow::Borrowed(raw)),
    };
    Ok(Cow::Owned(text))
}

pub(super) fn status(spec: &Spec, current: &Listing) -> Result<()> {
    let meta = &current.meta;
    if !spec.status
        || (spec.key == "dnsmgr"
            && (!(meta["status"] == true || meta["status"] == 1 || meta["status"] == "1")
                || matches!(meta["type"].as_str(), None | Some("cloudflare" | "dnsmgr"))))
    {
        return Err(invalid("服务商不支持原生启停解析记录"));
    }
    Ok(())
}

fn weights(spec: &Spec, backend: &str, old: Option<&Record>, r: &Record) -> Result<()> {
    let previous = old.and_then(|row| row.weight);
    if !spec.weight {
        return if previous == r.weight {
            Ok(())
        } else {
            Err(invalid("此服务商不支持设置权重"))
        };
    }
    let routed = matches!(r.kind.as_str(), "A" | "AAAA" | "CNAME");
    let valid = match (backend, r.weight) {
        ("aliyun", value) => {
            value == previous || previous.is_some() && matches!(value, Some(1..=100))
        }
        ("huoshan", None) => previous.is_none(),
        ("qingcloud", value) => {
            (old.is_none() || previous.is_some() == value.is_some())
                && (value.is_none() || matches!(r.kind.as_str(), "A" | "CNAME"))
        }
        ("tencenteo", Some(w)) => routed && w <= 100,
        ("jdcloud", Some(w)) => routed && w <= 100 && (r.kind != "CNAME" || w > 0),
        ("dnspod" | "huoshan", Some(w)) => (1..=100).contains(&w),
        ("huawei", Some(w)) => w <= 1000,
        ("dnsla", Some(w)) => routed && w > 0,
        ("bt", Some(_)) => r.kind != "MX",
        _ => true,
    };
    if !valid {
        return Err(invalid("该记录类型或套餐不支持所选权重，请检查服务商限制"));
    }
    Ok(())
}

pub(super) fn options(
    spec: &Spec,
    zone: &Zone,
    current: &Listing,
    old: Option<&Record>,
    r: &Record,
) -> Result<()> {
    let backend = current.backend(spec.key);
    let min = spec.min_ttl.max(current.min_ttl.unwrap_or_default());
    let max = match backend {
        "aliyunesa" | "tencenteo" | "huoshan" | "west" | "cloudflare" => 86_400,
        "dnspod" => 604_800,
        _ => i32::MAX as u32,
    };
    if r.ttl == 0 && !spec.auto_ttl
        || r.ttl > 0 && (spec.auto_ttl && spec.min_ttl == 0 || !(min..=max).contains(&r.ttl))
    {
        return Err(invalid("TTL 超出此域名允许的范围"));
    }
    let routed = matches!(r.kind.as_str(), "A" | "AAAA" | "CNAME");
    if !spec.proxy && r.proxied != old.is_some_and(|o| o.proxied)
        || r.proxied
            && (!routed
                || spec.key == "cloudflare"
                    && old.is_some_and(|o| o.kind == r.kind && o.meta == false))
    {
        return Err(invalid("该记录不支持代理"));
    }
    if r.kind == "CNAME"
        && r.value
            .trim_end_matches('.')
            .eq_ignore_ascii_case(&zone.fqdn(&r.name))
    {
        return Err(invalid("CNAME 记录不能指向自身"));
    }
    if let Some(p) = r.priority {
        let valid = match backend {
            "aliyun" => (1..=50).contains(&p),
            "tencenteo" | "baidu" => p <= 50,
            "west" => (1..=100).contains(&p),
            _ => true,
        };
        if !valid || r.value == "." && p != 0 {
            return Err(invalid("MX 优先级不在允许范围内"));
        }
    }
    let remark_changed = r.remark != old.map_or("", |o| o.remark.as_str());
    if !spec.remark && remark_changed {
        return Err(invalid("此服务商不支持修改备注"));
    }
    if remark_changed {
        match backend {
            "huoshan" if r.remark.chars().count() > 16 => {
                return Err(invalid("火山引擎的备注最多 16 个字符"));
            }
            "baidu" if r.remark.chars().count() > 255 => {
                return Err(invalid("百度云的备注最多 255 个字符"));
            }
            _ => (),
        }
    }
    weights(spec, backend, old, r)?;
    if spec.key == "dnsmgr" {
        // The remote controller trims form fields and converts several
        // values before calling its own adapter. Reject lossy conversions.
        if r.name == "0"
            || r.value == "0"
            || r.value.trim() != r.value
            || r.remark.trim() != r.remark
        {
            return Err(invalid("远端平台不能无损保存此主机名、记录值或备注"));
        }
        if matches!(backend, "aws" | "powerdns" | "qingcloud")
            && old.is_some_and(|o| !same_set(o, r))
        {
            return Err(invalid(
                "远端平台不支持安全地跨记录集移动，请直接接入服务商",
            ));
        }
        if backend == "qingcloud"
            && (r.value.contains(',') && old.is_none() || old.is_some_and(|o| o.weight != r.weight))
        {
            return Err(invalid("请直接接入青云以修改权重或添加含逗号的值"));
        }
        if backend == "tencenteo" && r.weight == Some(0) {
            return Err(invalid("远端平台无法保留 EdgeOne 的零权重"));
        }
        let remark = &current.meta["remark"];
        if remark_changed && (remark == 1 || remark == "1") {
            let mut expected = old
                .ok_or_else(|| invalid("远端平台不支持新增时设置备注"))?
                .clone();
            expected.remark.clone_from(&r.remark);
            if &expected != r {
                return Err(invalid("远端平台的备注需单独修改"));
            }
        }
    }
    match backend {
        "aliyunesa" if old.is_some_and(|o| o.name != r.name) => {
            Err(invalid("ESA 不支持直接修改主机记录名称"))
        }
        "baidu" if old.is_some_and(|o| o.line != r.line) => {
            Err(invalid("百度云不支持直接修改解析线路"))
        }
        "namesilo" if r.kind == "SRV" && !r.value.starts_with("0 ") => {
            Err(invalid("NameSilo 接口无法指定非零 SRV 优先级"))
        }
        "namesilo" | "technitium" if old.is_some_and(|o| o.kind != r.kind) => {
            Err(invalid("此服务商不支持直接修改记录类型"))
        }
        "west"
            if old.is_some_and(|o| {
                o.name != r.name || o.kind != r.kind || o.line != r.line || o.priority != r.priority
            }) =>
        {
            Err(invalid("西部数码仅支持修改记录值或 TTL"))
        }
        "tencenteo" if !routed && r.line != "Default" => {
            Err(invalid("EdgeOne 仅 A、AAAA 和 CNAME 记录支持解析线路"))
        }
        "dynadot" if r.kind == "SRV" && r.name == "@" => {
            Err(invalid("Dynadot 的 SRV 记录只能使用子域名"))
        }
        _ => Ok(()),
    }
}

fn same_set(a: &Record, b: &Record) -> bool {
    a.name == b.name && a.kind == b.kind && a.line == b.line
}

fn shared(backend: &str, other: &Record, old: Option<&Record>, new: Option<&Record>) -> Result<()> {
    let source = old.is_some_and(|r| {
        same_set(other, r)
            && (!matches!(backend, "huawei" | "qingcloud") || other.meta["id"] == r.meta["id"])
    });
    let destination = new.is_some_and(|r| {
        same_set(other, r)
            && (backend != "huawei" || r.weight.is_none() || r.weight == other.weight)
    });
    if (source || destination) && other.readonly {
        return Err(invalid("此记录集包含只读记录，无法安全写入"));
    }
    if let Some(r) = new {
        if source && matches!(backend, "huawei" | "qingcloud") && !same_set(other, r) {
            return Err(invalid(SHARED));
        }
        if destination
            && (other.ttl != r.ttl || backend != "technitium" && other.remark != r.remark)
            || backend == "huawei"
                && source
                && (r.enabled != other.enabled || r.weight != other.weight)
        {
            return Err(invalid(SHARED));
        }
    }
    Ok(())
}

fn conflicts(backend: &str, other: &Record, r: &Record) -> Result<()> {
    if other.name != r.name || other.line != r.line {
        return Ok(());
    }
    if backend == "tencenteo"
        && other.kind == r.kind
        && other.weight.is_some() != r.weight.is_some()
    {
        return Err(invalid(
            "EdgeOne 同一主机、类型和线路的记录必须同时设置或取消权重",
        ));
    }
    if other.kind == r.kind
        && other.priority == r.priority
        && snapshot::data(other) == snapshot::data(r)
    {
        return Err(invalid("已存在相同的解析记录"));
    }
    if backend == "cloudflare" {
        // Cloudflare flattens apex aliases. An implicit NS/SOA at the apex
        // isn't a user delegation. A delegated subdomain is exclusive.
        if r.name == "@"
            && (!matches!(r.kind.as_str(), "A" | "AAAA" | "CNAME")
                || !matches!(other.kind.as_str(), "A" | "AAAA" | "CNAME"))
        {
            return Ok(());
        }
        if other.kind != r.kind && (other.kind == "NS" || r.kind == "NS") {
            return Err(invalid("Cloudflare 的 NS 委派不能与其他记录同名"));
        }
    }
    if r.enabled
        && other.enabled
        && (r.kind == "CNAME" || other.kind == "CNAME")
        && !(r.kind == "CNAME"
            && other.kind == "CNAME"
            && r.weight.is_some()
            && other.weight.is_some())
    {
        return Err(invalid("同一主机和线路不能同时使用 CNAME 与其他解析记录"));
    }
    Ok(())
}

// Simulate edits in submission order. An invalid later item must be rejected
// before the first remote write, including conflicts created inside the batch.
pub(super) fn sequence(spec: &Spec, current: &Listing, edits: &[Edit]) -> Result<()> {
    // Dynadot can preserve forwarding entries but cannot edit them. Other
    // unknown entries in a zone-wide write must still block replacement.
    let unsafe_row = |r: &Record| {
        let preserved = spec.key == "dynadot"
            && current.meta["locked"] == false
            && matches!(r.kind.as_str(), "EMAIL" | "FORWARD" | "STEALTH")
            && r.meta["extra"].as_str().is_some_and(|s| !s.is_empty());
        r.readonly && !preserved
    };
    if current.meta["locked"] == true
        || current.meta["secondary"] == true
        || spec.scope == "zone" && current.records.iter().any(unsafe_row)
    {
        return Err(invalid("该域名仅支持查看"));
    }
    let backend = current.backend(spec.key);
    let mut rows: Vec<_> = current.records.iter().collect();
    for edit in edits {
        let (old, new) = match edit.change() {
            Change::Create(r) => (None, Some(r)),
            Change::Update { before, after } => (Some(before), Some(after)),
            Change::Delete(r) => (Some(r), None),
        };
        if let Some(before) = old {
            rows.retain(|r| r.id != before.id);
        }
        for other in &rows {
            if spec.scope == "rrset" {
                shared(backend, other, old, new)?;
            }
            if let Some(r) = new {
                if spec.scope == "zone" && r.ttl != other.ttl {
                    return Err(invalid(SHARED));
                }
                conflicts(backend, other, r)?;
            }
        }
        if let Some(r) = new {
            if rows.len() >= MAX_ITEMS {
                return Err(invalid("解析记录数量已达同步上限"));
            }
            if spec.key == "dynadot" {
                let root = r.name == "@";
                let count = rows.iter().filter(|o| (o.name == "@") == root).count();
                if count >= if root { 20 } else { 100 } {
                    return Err(invalid("Dynadot 最多支持 20 条根记录和 100 条子域记录"));
                }
            }
            rows.push(r);
        }
    }
    Ok(())
}
