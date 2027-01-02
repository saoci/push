use super::*;

pub(super) struct NameSilo;

const SUPPORTED: &[&str] = &["A", "AAAA", "CNAME", "MX", "TXT", "SRV", "CAA"];

async fn call(c: &Client, operation: &str, params: Value) -> DnsResult<Value> {
    let url = format!("https://www.namesilo.com/api/{operation}");
    let req = c
        .request("GET", &url)
        .await?
        .query(&[
            ("version", "1"),
            ("type", "json"),
            ("key", c.get("api_key")),
        ])
        .query(&params);
    let mut res = json_response(req).await?;
    check_code(&res["reply"]["code"], 300)?;
    Ok(res["reply"].take())
}

// Both listDomains response formats are in use: a flat list of objects with
// pager.total and the old nested domains.domain array of host names.
fn domain_page(mut r: Value) -> DnsResult<(Value, u32)> {
    let mut domains = r["domains"].take();
    let declared = number(&r["pager"]["total"]);
    if domains.is_null() && declared == Some(0) {
        return Ok((json!([]), 0));
    }
    if domains.is_object() {
        domains = domains["domain"].take();
    }
    if domains.is_string() {
        domains = json!([domains]);
    }
    let n = array(&domains)?.len() as u32;
    if !r["pager"].is_null() && declared.is_none() {
        return Err(BAD_REPLY);
    }
    Ok((domains, declared.unwrap_or(n)))
}

fn record(z: &Zone, v: &Value) -> DnsResult<Record> {
    let kind = required(&v["type"])?.to_ascii_uppercase();
    let mut value = required(&v["value"])?;
    if matches!(kind.as_str(), "CAA" | "SRV") {
        let mut parts = value.splitn(3, ':');
        if let (Some(x), Some(y), Some(data)) = (parts.next(), parts.next(), parts.next())
            && x.parse::<u16>().is_ok()
        {
            value = if kind == "CAA" {
                format!("{x} {y} \"{data}\"")
            } else {
                format!("{} {x} {y} {data}", number(&v["distance"]).unwrap_or(0))
            };
        }
    }
    Ok(Record {
        id: required(&v["record_id"])?,
        name: z.relative(v["host"].as_str().ok_or(BAD_REPLY)?),
        priority: priority(&kind, &v["distance"])?,
        ttl: number(&v["ttl"]).ok_or(BAD_REPLY)?,
        readonly: !SUPPORTED.contains(&kind.as_str())
            || kind == "SRV" && !matches!(srv_parts(&value), Ok((0, ..))),
        kind,
        value,
        ..Default::default()
    })
}

fn params(r: &Record) -> DnsResult<Value> {
    let host = if r.name == "@" { "" } else { &r.name };
    let mut p = json!({"rrhost":host,"rrttl":r.ttl,"rrvalue":r.value});
    match r.kind.as_str() {
        "MX" => p["rrdistance"] = json!(r.priority.ok_or(DnsError::Invalid("请填写 MX 优先级"))?),
        "SRV" => {
            let (priority, weight, port, target) = srv_parts(&r.value)?;
            if priority != 0 {
                return Err(DnsError::Invalid("NameSilo 接口无法指定非零 SRV 优先级"));
            }
            p["rrvalue"] = json!(format!("{weight}:{port}:{target}"));
        }
        "CAA" => {
            let (flags, tag, value) = caa_parts(&r.value)?;
            p["rrvalue"] = json!(format!("{flags}:{tag}:{value}"));
        }
        _ => {}
    }
    Ok(p)
}

#[async_trait]
impl Provider for NameSilo {
    fn spec(&self) -> Spec {
        Spec {
            types: SUPPORTED,
            note: "仅适用于 NameSilo 托管的解析。编辑后服务商会重新分配记录 ID，修改类型需新建记录。SRV 优先级仅支持 0。",
            ..Spec::new(
                "namesilo",
                "NameSilo",
                vec![Field::secret("api_key", "API Key")],
            )
        }
    }
    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        pages(
            |page, _| async move {
                domain_page(
                    call(c, "listDomains", json!({"page":page,"pageSize":PAGE_SIZE})).await?,
                )
            },
            |v| {
                let name = if v.is_string() {
                    required(v)?
                } else {
                    required(&v["domain"])?
                };
                Ok(Zone::new(&name, &name))
            },
        )
        .await
    }
    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let res = call(c, "dnsListRecords", json!({"domain":z.name})).await?;
        let rows = &res["resource_record"];
        let records = if rows.is_object() {
            vec![record(z, rows)?]
        } else {
            array(rows)?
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
        let (operation, mut p) = match change {
            Change::Create(r) => {
                let mut p = params(r)?;
                p["rrtype"] = json!(r.kind);
                ("dnsAddRecord", p)
            }
            Change::Update { before, after } => {
                if before.kind != after.kind {
                    return Err(DnsError::Invalid("NameSilo 不支持直接修改记录类型"));
                }
                let mut p = params(after)?;
                p["rrid"] = json!(before.id);
                ("dnsUpdateRecord", p)
            }
            Change::Delete(r) => ("dnsDeleteRecord", json!({"rrid":r.id})),
        };
        p["domain"] = json!(z.name);
        let res = call(c, operation, p).await?;
        if !matches!(change, Change::Delete(_)) {
            required(&res["record_id"])?;
        }
        Ok(())
    }
}
