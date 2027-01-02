use super::*;

pub(super) struct Cloudflare;

async fn call(c: &Client, method: &str, path: &str, params: Value) -> DnsResult<Value> {
    let url = format!("https://api.cloudflare.com/client/v4/zones{path}");
    let req = c.request(method, &url).await?;
    let req = if c.get("email").is_empty() {
        req.bearer_auth(c.get("token"))
    } else {
        req.header("X-Auth-Key", c.get("token"))
            .header("X-Auth-Email", c.get("email"))
    };
    let req = match method {
        "GET" => req.query(&params),
        "DELETE" => req,
        _ => req.json(&params),
    };
    let data = json_response(req).await?;
    match data["success"].as_bool() {
        Some(true) => Ok(data),
        Some(false) => Err(REJECTED),
        None => Err(BAD_REPLY),
    }
}

fn identifier(id: &str) -> DnsResult<&str> {
    if id.is_empty()
        || !id
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'-'))
    {
        return Err(BAD_REPLY);
    }
    Ok(id)
}

async fn list(c: &Client, path: &str, page: usize, size: usize) -> DnsResult<(Value, u32)> {
    let mut data = call(c, "GET", path, json!({"page":page,"per_page":size})).await?;
    let count = number(&data["result_info"]["total_count"]).ok_or(BAD_REPLY)?;
    if let Some(actual) = number(&data["result_info"]["page"])
        && actual as usize != page
    {
        return Err(BAD_REPLY);
    }
    Ok((data["result"].take(), count))
}

// Cloudflare returns TXT in zone-file notation, often split into several
// quoted chunks. Show the joined content to match a record written in the UI.
fn decode_txt(value: &str) -> DnsResult<String> {
    if !value.starts_with('"') {
        return Ok(value.into());
    }
    let mut out = String::new();
    for part in serde_json::Deserializer::from_str(value).into_iter::<String>() {
        out.push_str(&part.map_err(|_| BAD_REPLY)?);
    }
    Ok(out)
}

fn record(z: &Zone, row: &Value) -> DnsResult<Record> {
    let kind = required(&row["type"])?;
    let data = &row["data"];
    let ttl = number(&row["ttl"]).ok_or(BAD_REPLY)?;
    let proxied = row["proxied"].as_bool().unwrap_or(false);
    let mut readonly = !TYPES.contains(&kind.as_str())
        || [
            "managed_by_apps",
            "managed_by_argo_tunnel",
            "managed_by_cloudflare",
            "auto_added",
        ]
        .iter()
        .any(|k| row["meta"][k] == true);
    let value = match kind.as_str() {
        "CAA" if data.is_object() => format!(
            "{} {} \"{}\"",
            required(&data["flags"])?,
            required(&data["tag"])?,
            data["value"].as_str().ok_or(BAD_REPLY)?
        ),
        "SRV" if data.is_object() => format!(
            "{} {} {} {}",
            required(&data["priority"])?,
            required(&data["weight"])?,
            required(&data["port"])?,
            required(&data["target"])?
        ),
        "TXT" => {
            let content = row["content"].as_str().ok_or(BAD_REPLY)?;
            decode_txt(content).unwrap_or_else(|_| {
                readonly = true;
                content.to_owned()
            })
        }
        _ => row["content"].as_str().ok_or(BAD_REPLY)?.into(),
    };
    Ok(Record {
        id: identifier(&required(&row["id"])?)?.into(),
        name: z.relative(&required(&row["name"])?),
        priority: priority(&kind, &row["priority"])?,
        kind,
        value,
        ttl: if ttl == 1 || proxied { 0 } else { ttl },
        proxied,
        remark: text(&row["comment"]),
        readonly,
        meta: row["proxiable"].clone(),
        ..Default::default()
    })
}

fn payload(z: &Zone, r: &Record, before: Option<&Record>) -> DnsResult<Value> {
    if !r.enabled {
        return Err(DnsError::Invalid("Cloudflare 不支持暂停解析记录"));
    }
    let can_proxy = matches!(r.kind.as_str(), "A" | "AAAA" | "CNAME");
    if r.proxied && (!can_proxy || before.is_some_and(|b| b.kind == r.kind && b.meta == false)) {
        return Err(DnsError::Invalid("此记录不支持 Cloudflare 代理"));
    }
    if r.proxied && r.ttl != 0 {
        return Err(DnsError::Invalid("代理记录仅支持自动 TTL"));
    }
    // PATCH keeps untouched tags, routing settings and original TXT splitting.
    let mut p = json!({
        "type": r.kind,
        "name": z.fqdn(&r.name),
        "ttl": if r.ttl == 0 { 1 } else { r.ttl },
    });
    if can_proxy {
        p["proxied"] = json!(r.proxied)
    }
    if !r.remark.is_empty() || before.is_some_and(|b| !b.remark.is_empty()) {
        p["comment"] = json!(r.remark);
    }
    if r.kind == "MX" {
        p["priority"] = json!(r.priority.ok_or(DnsError::Invalid("请填写 MX 优先级"))?)
    }
    if before.is_some_and(|b| b.kind == r.kind && b.value == r.value) {
        return Ok(p);
    }
    match r.kind.as_str() {
        "CAA" => {
            let (flags, tag, value) = caa_parts(&r.value)?;
            p["data"] = json!({"flags":flags,"tag":tag,"value":value});
        }
        "SRV" => {
            let (priority, weight, port, target) = srv_parts(&r.value)?;
            p["data"] = json!({"priority":priority,"weight":weight,"port":port,"target":target});
        }
        "TXT" => p["content"] = Value::String(json!(r.value).to_string()),
        _ => p["content"] = json!(r.value),
    }
    Ok(p)
}

#[async_trait]
impl Provider for Cloudflare {
    fn spec(&self) -> Spec {
        Spec {
            types: TYPES,
            proxy: true,
            remark: true,
            auto_ttl: true,
            note: "推荐使用指定区域的 API Token，需区域读取与 DNS 编辑权限。仅使用全局 API Key 时填写邮箱。开启代理后 TTL 为自动。",
            ..Spec::new(
                "cloudflare",
                "Cloudflare",
                vec![
                    Field::secret("token", "API Token 或全局 API Key"),
                    Field::text("email", "全局 API Key 对应邮箱").optional(),
                ],
            )
        }
    }
    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        pages(
            |page, _| list(c, "", page, 50),
            |v| {
                Ok(Zone::new(
                    identifier(&required(&v["id"])?)?,
                    required(&v["name"])?,
                ))
            },
        )
        .await
    }
    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let path = format!("/{}/dns_records", identifier(&z.id)?);
        let records = pages(|page, _| list(c, &path, page, PAGE_SIZE), |v| record(z, v)).await?;
        Ok(Listing {
            records,
            ..Default::default()
        })
    }
    async fn apply(&self, c: &Client, z: &Zone, _: &Listing, change: Change<'_>) -> DnsResult<()> {
        let mut path = format!("/{}/dns_records", identifier(&z.id)?);
        let (method, id, body) = match change {
            Change::Create(r) => ("POST", None, payload(z, r, None)?),
            Change::Update { before, after } => (
                "PATCH",
                Some(identifier(&before.id)?),
                payload(z, after, Some(before))?,
            ),
            Change::Delete(r) => ("DELETE", Some(identifier(&r.id)?), Value::Null),
        };
        if let Some(id) = id {
            path.push('/');
            path.push_str(id);
        }
        let result = call(c, method, &path, body).await?;
        let confirmed = required(&result["result"]["id"])?;
        if id.is_some_and(|id| id != confirmed) {
            return Err(BAD_REPLY);
        }
        Ok(())
    }
}
