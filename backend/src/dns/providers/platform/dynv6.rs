use super::*;

pub(super) struct Dynv6;

const SUPPORTED: &[&str] = &["A", "AAAA", "CNAME", "MX", "TXT", "SRV", "CAA", "SPF"];

async fn request(c: &Client, method: &str, path: &str) -> DnsResult<reqwest::RequestBuilder> {
    let url = format!("https://dynv6.com/api/v2/zones{path}");
    Ok(c.request(method, &url).await?.bearer_auth(c.get("token")))
}

fn record(z: &Zone, v: &Value) -> DnsResult<Record> {
    if !v["zoneID"].is_null() && text(&v["zoneID"]) != z.id {
        return Err(BAD_REPLY);
    }
    let kind = required(&v["type"])?.to_ascii_uppercase();
    let data = v["data"].as_str().ok_or(BAD_REPLY)?;
    // A literal root target is meaningful for null MX and unavailable SRV.
    let target = if data == "." {
        data
    } else {
        data.trim_end_matches('.')
    };
    let value = match kind.as_str() {
        "SRV" => format!(
            "{} {} {} {}",
            required(&v["priority"])?,
            required(&v["weight"])?,
            required(&v["port"])?,
            target
        ),
        "CAA" => format!(
            "{} {} \"{}\"",
            required(&v["flags"])?,
            required(&v["tag"])?,
            data
        ),
        "MX" | "CNAME" => target.to_owned(),
        _ => data.to_string(),
    };
    let mut readonly = !SUPPORTED.contains(&kind.as_str());
    // An IPv6 suffix or EUI-64 identifier is not a static IPv6 address. Never
    // replace it with the API's current expanded address on an unrelated edit.
    if kind == "AAAA" && data.parse::<std::net::Ipv6Addr>().is_err() {
        readonly = true
    }
    Ok(Record {
        id: required(&v["id"])?,
        name: z.relative(v["name"].as_str().ok_or(BAD_REPLY)?),
        priority: priority(&kind, &v["priority"])?,
        ttl: 0,
        kind,
        value,
        readonly,
        ..Default::default()
    })
}

fn fields(z: &Zone, r: &Record) -> DnsResult<Value> {
    if r.ttl != 0 {
        return Err(DnsError::Invalid("dynv6 不提供记录级 TTL 设置"));
    }
    let name = if r.name == "@" { &z.name } else { &r.name };
    let mut p = json!({"name":name,"type":r.kind,"data":r.value});
    match r.kind.as_str() {
        "CNAME" | "MX" => {
            p["data"] = json!(target_name(&r.value));
            if r.kind == "MX" {
                p["priority"] = json!(r.priority.ok_or(DnsError::Invalid("请填写 MX 优先级"))?)
            }
        }
        "SRV" => {
            let (priority, weight, port, target) = srv_parts(&r.value)?;
            p["data"] = json!(target_name(target));
            p["priority"] = json!(priority);
            p["weight"] = json!(weight);
            p["port"] = json!(port);
        }
        "CAA" => {
            let (flags, tag, value) = caa_parts(&r.value)?;
            p["data"] = json!(value);
            p["flags"] = json!(flags);
            p["tag"] = json!(tag);
        }
        _ => {}
    }
    Ok(p)
}

#[async_trait]
impl Provider for Dynv6 {
    fn spec(&self) -> Spec {
        Spec {
            types: SUPPORTED,
            min_ttl: 0,
            auto_ttl: true,
            note: "使用 REST API 令牌。TTL 由 dynv6 管理，动态 IPv6 后缀记录仅供查看。",
            ..Spec::new("dynv6", "dynv6", vec![Field::secret("token", "API Token")])
        }
    }
    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        let res = json_response(request(c, "GET", "").await?).await?;
        array(&res)?
            .iter()
            .map(|row| {
                let id = numeric_id(&required(&row["id"])?)?;
                Ok(Zone::new(id.to_string(), required(&row["name"])?))
            })
            .collect()
    }
    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let path = format!("/{}/records", numeric_id(&z.id)?);
        let res = json_response(request(c, "GET", &path).await?).await?;
        let records = if res.is_object() {
            vec![record(z, &res)?]
        } else {
            array(&res)?
                .iter()
                .map(|v| record(z, v))
                .collect::<DnsResult<_>>()?
        };
        Ok(Listing {
            records,
            ..Default::default()
        })
    }
    async fn apply(&self, c: &Client, z: &Zone, _: &Listing, change: Change<'_>) -> DnsResult<()> {
        let mut path = format!("/{}/records", numeric_id(&z.id)?);
        let (method, id, body) = match change {
            Change::Create(r) => ("POST", None, Some(fields(z, r)?)),
            Change::Update { before, after } => (
                "PATCH",
                Some(numeric_id(&before.id)?),
                Some(fields(z, after)?),
            ),
            Change::Delete(r) => ("DELETE", Some(numeric_id(&r.id)?), None),
        };
        if let Some(id) = id {
            path.push_str(&format!("/{id}"))
        }
        let req = request(c, method, &path).await?;
        let reply = send(if let Some(body) = body {
            req.json(&body)
        } else {
            req
        })
        .await?;
        if reply.status == 204 && method != "POST" {
            return Ok(());
        }
        let result: Value = serde_json::from_str(&reply.body).map_err(|_| BAD_REPLY)?;
        let returned = numeric_id(&required(&result["id"])?)?;
        if id.is_some_and(|expected| expected != returned) {
            return Err(BAD_REPLY);
        }
        Ok(())
    }
}
