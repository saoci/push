use super::*;

pub(super) struct Baidu;

const TYPES: &[&str] = &["A", "AAAA", "CNAME", "MX", "TXT", "NS", "SRV"];
const BASE: &str = "/v1/dns/zone";

async fn call(
    c: &Client,
    method: &'static str,
    path: &str,
    query: Value,
    body: Option<Value>,
) -> DnsResult<Value> {
    let time = utc().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let mut req = Request::new(method, "dns.baidubce.com", path, &query);
    req.header("x-bce-date", &time);
    if let Some(body) = body {
        req.json(&body);
    }
    let auth = req.bce(c, &time);
    let reply = send(req.build(c, auth).await?).await?;
    // Baidu returns HTTP 200 with no payload for successful mutations.
    if method != "GET" && reply.body.is_empty() {
        return Ok(Value::Null);
    }
    let data: Value = serde_json::from_str(&reply.body).map_err(|_| BAD_REPLY)?;
    if !data["code"].is_null() {
        return Err(api_error(&data["code"]));
    }
    if !data.is_object() || method != "GET" && data != json!({}) {
        return Err(BAD_REPLY);
    }
    Ok(data)
}

async fn list(c: &Client, path: &str, key: &str) -> DnsResult<Vec<Value>> {
    let mut params = json!({"maxKeys":1000});
    let mut all = Vec::new();
    let mut markers = HashSet::new();
    let mut ids = HashSet::new();
    for _ in 0..MAX_PAGES {
        let mut page = call(c, "GET", path, params.clone(), None).await?;
        let more = page["isTruncated"].as_bool().ok_or(BAD_REPLY)?;
        let rows = page[key].as_array_mut().ok_or(BAD_REPLY)?;
        if all.len() + rows.len() > MAX_ITEMS {
            return Err(TOO_MANY);
        }
        for row in rows.iter() {
            if !ids.insert(required(&row["id"])?) {
                return Err(BAD_REPLY);
            }
        }
        all.append(rows);
        if !more {
            return Ok(all);
        }
        let cursor = required(&page["nextMarker"])?;
        if !markers.insert(cursor.clone()) {
            return Err(BAD_REPLY);
        }
        params["marker"] = json!(cursor);
    }
    Err(TOO_MANY)
}

fn record(row: &Value) -> DnsResult<Record> {
    let kind = required(&row["type"])?;
    let name = required(&row["rr"])?.to_ascii_lowercase();
    let failed = row["status"] == "failed";
    Ok(Record {
        id: required(&row["id"])?,
        priority: mx(&kind, &row["priority"])?,
        readonly: failed || !TYPES.contains(&kind.as_str()) || kind == "NS" && name == "@",
        name,
        kind,
        value: required(&row["value"])?,
        ttl: number(&row["ttl"]).ok_or(BAD_REPLY)?,
        line: required(&row["line"])?,
        enabled: !failed && status(&row["status"])?,
        remark: text(&row["description"]),
        ..Default::default()
    })
}

fn payload(r: &Record) -> DnsResult<Value> {
    if r.priority.is_some_and(|p| p > 50) {
        return Err(DnsError::Invalid("百度云 MX 优先级不能超过 50"));
    }
    let mut body =
        json!({"rr":r.name,"type":r.kind,"value":r.value,"ttl":r.ttl,"description":r.remark});
    if let Some(priority) = r.priority {
        body["priority"] = json!(priority);
    }
    Ok(body)
}

#[async_trait]
impl Provider for Baidu {
    fn spec(&self) -> Spec {
        Spec {
            types: TYPES,
            status: true,
            remark: true,
            min_ttl: 1,
            note: "线路仅在新增记录时指定。修改线路需先新增记录，再移除旧记录。",
            ..Spec::new("baidu", "百度云 DNS", access_keys("Secret Access Key"))
        }
    }
    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        list(c, BASE, "zones")
            .await?
            .iter()
            .map(|r| zone(r, "id", "name", "recordCount"))
            .collect()
    }
    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let records = list(c, &format!("{BASE}/{}/record", escape(&z.name)), "records")
            .await?
            .iter()
            .map(record)
            .collect::<DnsResult<Vec<_>>>()?;
        let lines = [
            ("default", "默认"),
            ("ct", "电信"),
            ("cnc", "联通"),
            ("cmnet", "移动"),
            ("edu", "教育网"),
            ("search", "百度搜索"),
        ]
        .into_iter()
        .map(|(id, name)| Line::new(id, name))
        .collect();
        Ok(listing(records, lines, None))
    }
    async fn apply(&self, c: &Client, z: &Zone, _: &Listing, change: Change<'_>) -> DnsResult<()> {
        let base = format!("{BASE}/{}/record", escape(&z.name));
        let mut query = json!({"clientToken":uuid::Uuid::new_v4().to_string()});
        let (method, path, body) = match change {
            Change::Create(r) => {
                let mut body = payload(r)?;
                body["line"] = json!(r.line);
                ("POST", base, Some(body))
            }
            Change::Update { before, after } => {
                let path = format!("{base}/{}", segment(&before.id)?);
                if before.enabled != after.enabled {
                    query[if after.enabled { "enable" } else { "disable" }] = json!("");
                    ("PUT", path, None)
                } else {
                    if before.line != after.line {
                        return Err(DnsError::Invalid("百度云不支持直接修改解析线路"));
                    }
                    ("PUT", path, Some(payload(after)?))
                }
            }
            Change::Delete(r) => ("DELETE", format!("{base}/{}", segment(&r.id)?), None),
        };
        call(c, method, &path, query, body).await?;
        Ok(())
    }
}
