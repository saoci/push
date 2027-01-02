//! Dynadot API3. set_dns2 is a *complete* replacement, including records
//! managed outside Gateway such as email forwarding and HTTP redirects.
use super::*;
use std::collections::HashSet;

pub(super) struct Dynadot;
const TYPES: &[&str] = &["A", "AAAA", "CNAME", "MX", "TXT", "SRV"];
const LIMITS: [usize; 2] = [20, 100];
const BLOCKED: DnsError =
    DnsError::Invalid("当前域名包含无法安全写回的 Dynadot 记录，请在服务商后台处理");
type Params = BTreeMap<String, String>;

async fn request(c: &Client, command: &str, params: Params) -> DnsResult<Value> {
    let req = c
        .request("GET", "https://api.dynadot.com/api3.json")
        .await?
        .query(&[("key", c.get("api_key")), ("command", command)])
        .query(&params);
    let data = json_response(req).await?;
    let key = match command {
        "get_dns" => "GetDnsResponse",
        "set_dns2" => "SetDnsResponse",
        "list_domain" => "ListDomainInfoResponse",
        _ => return Err(INVALID_VALUE),
    };
    let payload = data.get(key).unwrap_or(&data);
    if payload.get("ResponseCode").is_none() {
        return Err(BAD_REPLY);
    }
    if number(&payload["ResponseCode"]) != Some(0)
        || payload["Status"]
            .as_str()
            .is_some_and(|s| !s.eq_ignore_ascii_case("success"))
    {
        return Err(REJECTED);
    }
    Ok(payload.clone())
}

fn rows(v: &Value) -> DnsResult<&[Value]> {
    match v {
        Value::Object(_) => Ok(std::slice::from_ref(v)),
        Value::Null => Ok(&[]),
        _ => listing(v),
    }
}

// A newly introduced field may hold settings that set_dns2 implicitly clears.
// Keep listing the zone, but do not replace a configuration we can't encode.
fn unknown_fields(v: &Value, known: &[&str]) -> bool {
    v.as_object().is_none_or(|fields| {
        fields
            .iter()
            .any(|(key, value)| !known.contains(&key.as_str()) && !value.is_null() && value != "")
    })
}

fn parse(settings: &Value) -> DnsResult<Listing> {
    if !string(&settings["Type"])?.eq_ignore_ascii_case("Dynadot DNS") {
        return Err(DnsError::Rejected("该域名未使用 Dynadot DNS 解析"));
    }
    if settings.get("MainDomains").is_none() && settings.get("SubDomains").is_none() {
        return Err(BAD_REPLY);
    }
    let ttl = number(&settings["TTL"]);
    let locked = unknown_fields(settings, &["Type", "TTL", "MainDomains", "SubDomains"]);
    let mut result = Listing {
        meta: json!({"ttl":ttl.unwrap_or(3600),"locked":locked}),
        ..Listing::default()
    };
    let mut seen = HashSet::new();
    for (bucket, limit) in ["MainDomains", "SubDomains"].into_iter().zip(LIMITS) {
        let entries = rows(&settings[bucket])?;
        if result.records.len() + entries.len() > MAX_ITEMS {
            return Err(TOO_MANY);
        }
        if entries.len() > limit {
            result.meta["locked"] = json!(true);
        }
        for (index, row) in entries.iter().enumerate() {
            let ttl = ttl.ok_or(BAD_REPLY)?;
            let name = if bucket == "MainDomains" {
                "@".to_string()
            } else {
                string(row.get("Subhost").unwrap_or(&row["Subdomain"]))?.to_ascii_lowercase()
            };
            let kind = string(&row["RecordType"])?.to_ascii_uppercase();
            let mut value = row["Value"].as_str().ok_or(BAD_REPLY)?.to_string();
            let mut extra = ["Value2", "Distance", "ForwardType", "Title", "Alias"]
                .iter()
                .map(|k| text(&row[k]))
                .find(|s| !s.is_empty())
                .unwrap_or_default();
            let mut priority = None;
            let mut preserve = !unknown_fields(
                row,
                &[
                    "RecordType",
                    "Value",
                    "Value2",
                    "Distance",
                    "ForwardType",
                    "Title",
                    "Alias",
                    "Subhost",
                    "Subdomain",
                    "Priority",
                    "Weight",
                    "Port",
                ],
            );
            match kind.as_str() {
                "A" | "AAAA" | "TXT" | "CNAME" => preserve &= extra.is_empty(),
                "MX" => {
                    priority = extra.parse().ok();
                    preserve &= priority.is_some();
                }
                "FORWARD" => match extra.as_str() {
                    "1" | "2" => {}
                    "301" => extra = "1".into(),
                    "302" => extra = "2".into(),
                    _ => preserve = false,
                },
                "STEALTH" | "EMAIL" => preserve &= !extra.is_empty(),
                "SRV" if name != "@" => {
                    if let (Some(p), Some(w)) = (number(&row["Priority"]), number(&row["Weight"])) {
                        let port = if extra.is_empty() {
                            text(&row["Port"])
                        } else {
                            std::mem::take(&mut extra)
                        };
                        value = format!("{p} {w} {port} {value}");
                    }
                    preserve &= split_srv(&value).is_ok();
                }
                _ => preserve = false,
            }
            if !preserve || ttl < 300 {
                result.meta["locked"] = json!(true);
            }
            let mut r = Record {
                readonly: !TYPES.contains(&kind.as_str()),
                name,
                kind,
                value,
                priority,
                ttl,
                meta: json!({"extra":extra}),
                ..Record::default()
            };
            r.id = r.stable_id();
            if !seen.insert(r.id.clone()) {
                r.id = format!("{}-{index}", r.id);
            }
            result.records.push(r);
        }
    }
    if result.meta["locked"] == true {
        for row in &mut result.records {
            row.readonly = true;
        }
    }
    Ok(result)
}

fn add(params: &mut Params, r: &Record, indices: &mut [usize; 2], existing: bool) -> DnsResult<()> {
    let sub = r.name != "@";
    let key = if sub { "sub" } else { "main" };
    let i = &mut indices[usize::from(sub)];
    if *i >= LIMITS[usize::from(sub)] {
        return Err(DnsError::Invalid(
            "Dynadot 最多支持 20 条根记录和 100 条子域记录",
        ));
    }
    if sub {
        params.insert(format!("subdomain{i}"), r.name.clone());
    } else if r.kind == "SRV" {
        return Err(DnsError::Invalid("Dynadot 仅允许在子域名添加 SRV"));
    }
    params.insert(format!("{key}_record_type{i}"), r.kind.to_ascii_lowercase());
    params.insert(format!("{key}_record{i}"), r.value.clone());
    let extra = if existing {
        text(&r.meta["extra"])
    } else if r.kind == "MX" {
        r.priority.ok_or(INVALID_VALUE)?.to_string()
    } else {
        String::new()
    };
    if !extra.is_empty() {
        params.insert(format!("{key}_recordx{i}"), extra);
    }
    *i += 1;
    Ok(())
}

fn payload(z: &Zone, current: &Listing, change: Change<'_>) -> DnsResult<Params> {
    if current.meta["locked"] != false {
        return Err(BLOCKED);
    }
    let (before, after) = parts(change);
    if before.is_some_and(|r| r.readonly)
        || after.is_some_and(|r| !TYPES.contains(&r.kind.as_str()))
    {
        return Err(UNSUPPORTED);
    }
    let stored = number(&current.meta["ttl"]).ok_or(STALE)?;
    let ttl = after.map_or(stored, |r| r.ttl);
    if ttl != stored && current.records.len() > usize::from(before.is_some()) {
        return Err(SHARED);
    }
    let mut params = Params::from([
        ("domain".to_string(), z.name.clone()),
        ("ttl".to_string(), ttl.to_string()),
    ]);
    let mut indices = [0, 0];
    let mut found = before.is_none();
    for row in &current.records {
        if Some(row) == before {
            if found {
                return Err(STALE);
            }
            found = true;
            if let Some(new) = after {
                add(&mut params, new, &mut indices, false)?;
            }
        } else {
            if after.is_some_and(|new| same_set(row, new) && same_data(row, new)) {
                return Err(DUPLICATE);
            }
            add(&mut params, row, &mut indices, true)?;
        }
    }
    if !found {
        return Err(STALE);
    }
    if let Change::Create(r) = change {
        add(&mut params, r, &mut indices, false)?;
    }
    Ok(params)
}

#[async_trait]
impl Provider for Dynadot {
    fn spec(&self) -> Spec {
        Spec {
            scope: "zone",
            min_ttl: 300,
            types: TYPES,
            note: "仅管理已使用 Dynadot DNS 的域名。请将服务器出口 IP 加入 API 白名单。全域共用 TTL，提交将写回完整配置。",
            ..Spec::new(
                "dynadot",
                "Dynadot",
                vec![Field::secret("api_key", "API Key")],
            )
        }
    }
    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        let mut zones = Vec::new();
        let mut seen = HashSet::new();
        for index in 1..=MAX_PAGES {
            let params = Params::from([
                ("count_per_page".into(), "100".into()),
                ("page_index".into(), index.to_string()),
                ("sort".into(), "NameAsc".into()),
            ]);
            let data = request(c, "list_domain", params).await?;
            let page = rows(data.get("MainDomains").ok_or(BAD_REPLY)?)?;
            if zones.len() + page.len() > MAX_ITEMS {
                return Err(TOO_MANY);
            }
            for row in page {
                let name = string(&row["Name"])?;
                let z = Zone::new(name, name);
                if !seen.insert(z.name.clone()) {
                    return Err(TOO_MANY);
                }
                zones.push(z);
            }
            if let Some(total) = number(&data["Total"]) {
                if zones.len() == total as usize {
                    return Ok(zones);
                }
                if page.is_empty() || zones.len() > total as usize {
                    return Err(BAD_REPLY);
                }
            } else if page.len() < 100 {
                return Ok(zones);
            }
        }
        Err(TOO_MANY)
    }
    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let data = request(
            c,
            "get_dns",
            Params::from([("domain".into(), z.name.clone())]),
        )
        .await?;
        let info = data.get("GetDns").unwrap_or(&data);
        parse(&info["NameServerSettings"])
    }
    async fn apply(
        &self,
        c: &Client,
        z: &Zone,
        current: &Listing,
        change: Change<'_>,
    ) -> DnsResult<()> {
        let params = payload(z, current, change)?;
        request(c, "set_dns2", params).await.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dns::transport::test::fixture;

    fn settings() -> Value {
        json!({"Type":"Dynadot DNS","TTL":"300",
        "MainDomains":[{"RecordType":"A","Value":"192.0.2.1"},{"RecordType":"MX","Value":"mx.example.com","Distance":"0"}],
        "SubDomains":[{"Subhost":"www","RecordType":"forward","Value":"https://other.example/?a=2&b=3","ForwardType":"2"},
        {"Subhost":"alias","RecordType":"email","Value":"mail@example.com","Alias":"admin"}]})
    }
    #[tokio::test]
    async fn entire_zone_preserves_forwarding_email_and_zero_mx_priority() {
        let keys = Credentials::from([("api_key".into(), "secret".into())]);
        let (c,service)=fixture(keys,vec![
           (200,json!({"ListDomainInfoResponse":{"ResponseCode":0,"Status":"success","MainDomains":[{"Name":"example.com"}]}}).to_string()),
           (200,json!({"GetDnsResponse":{"ResponseCode":"0","Status":"success","GetDns":{"NameServerSettings":settings()}}}).to_string()),
           (200,json!({"SetDnsResponse":{"ResponseCode":0,"Status":"success"}}).to_string()),
           (200,json!({"SetDnsResponse":{"ResponseCode":-1,"Status":"error"}}).to_string())
        ]).await;
        let z = &Dynadot.zones(&c).await.unwrap()[0];
        let rows = Dynadot.records(&c, z).await.unwrap();
        let before = &rows.records[0];
        let ttl = Record {
            ttl: 600,
            ..before.clone()
        };
        assert_eq!(
            Dynadot
                .apply(
                    &c,
                    z,
                    &rows,
                    Change::Update {
                        before,
                        after: &ttl
                    }
                )
                .await,
            Err(SHARED)
        );
        let after = Record {
            value: "192.0.2.2".into(),
            ..before.clone()
        };
        Dynadot
            .apply(
                &c,
                z,
                &rows,
                Change::Update {
                    before,
                    after: &after,
                },
            )
            .await
            .unwrap();
        assert_eq!(
            Dynadot.apply(&c, z, &rows, Change::Delete(before)).await,
            Err(REJECTED)
        );
        let req = service.requests.lock().unwrap();
        let query: Params =
            serde_urlencoded::from_str(req[2].uri.split_once('?').unwrap().1).unwrap();
        assert_eq!(query["command"], "set_dns2");
        assert_eq!(query["main_record0"], "192.0.2.2");
        assert_eq!(query["main_recordx1"], "0");
        assert_eq!(query["sub_record0"], "https://other.example/?a=2&b=3");
        assert_eq!(query["sub_recordx0"], "2");
        assert_eq!(query["sub_recordx1"], "admin");
    }
    #[test]
    fn cannot_drop_unknown_fields_or_unspecified_settings() {
        let z = Zone::new("z", "example.com");
        for field in ["RecordType", "UnknownSetting"] {
            let mut data = settings();
            data["MainDomains"][1][field] = json!("future");
            let rows = parse(&data).unwrap();
            assert!(rows.records.iter().all(|r| r.readonly));
            assert_eq!(
                payload(&z, &rows, Change::Delete(&rows.records[0])),
                Err(BLOCKED)
            );
        }
        let mut data = settings();
        data["TTL"] = Value::Null;
        assert!(matches!(parse(&data), Err(BAD_REPLY)));
        assert!(parse(&json!({"Type":"Dynadot DNS"})).is_err());
        assert!(parse(&json!({"Type":"Dynadot Parking","MainDomains":[]})).is_err());
    }

    #[test]
    fn create_cannot_exceed_main_or_subdomain_limits() {
        let z = Zone::new("z", "example.com");
        for (key, size, name) in [("MainDomains", 20, "@"), ("SubDomains", 100, "www")] {
            let mut data = settings();
            data[key] = (0..size)
                .map(|n| {
                    json!({
                        "RecordType":"A","Subhost":"www","Value":format!("192.0.2.{n}")
                    })
                })
                .collect();
            let rows = parse(&data).unwrap();
            let add = Record {
                name: name.into(),
                ttl: 300,
                value: "192.0.2.120".into(),
                ..Record::default()
            };
            assert!(matches!(
                payload(&z, &rows, Change::Create(&add)),
                Err(DnsError::Invalid(_))
            ));
        }
    }
}
