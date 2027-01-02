use super::*;

pub(super) struct DnsLa;

const TYPE_IDS: &[(u32, &str)] = &[
    (1, "A"),
    (28, "AAAA"),
    (5, "CNAME"),
    (2, "NS"),
    (15, "MX"),
    (16, "TXT"),
    (33, "SRV"),
    (257, "CAA"),
];

async fn call(c: &Client, method: &str, path: &str, params: Value) -> DnsResult<Value> {
    let req = c
        .request(method, &format!("https://api.dns.la/api/{path}"))
        .await?
        .basic_auth(c.get("api_id"), Some(c.get("api_secret")));
    let req = match method {
        "GET" | "DELETE" => req.query(&params),
        _ => req.json(&params),
    };
    let mut res = json_response(req).await?;
    check_code(&res["code"], 200)?;
    Ok(res["data"].take())
}

fn line_id(v: &Value) -> String {
    let id = text(v);
    if id == "0" { String::new() } else { id }
}

fn record(row: &Value) -> DnsResult<Record> {
    let code = number(&row["type"]).ok_or(BAD_REPLY)?;
    let kind = TYPE_IDS
        .iter()
        .find_map(|(id, t)| (*id == code).then(|| t.to_string()))
        .unwrap_or_else(|| format!("TYPE{code}"));
    let readonly = !TYPES.contains(&kind.as_str());
    Ok(Record {
        id: required(&row["id"])?,
        name: relative(&row["host"])?,
        priority: priority(&kind, &row["preference"])?,
        kind,
        value: required(&row["data"])?,
        ttl: number(&row["ttl"]).ok_or(BAD_REPLY)?,
        line: line_id(&row["lineId"]),
        enabled: !flag(&row["disable"])?,
        weight: number(&row["weight"]).filter(|v| *v > 0),
        readonly,
        ..Default::default()
    })
}

fn payload(r: &Record) -> DnsResult<Value> {
    let code = TYPE_IDS
        .iter()
        .find_map(|(id, t)| (*t == r.kind).then_some(*id))
        .ok_or(DnsError::Invalid("DNSLA 不支持该记录类型"))?;
    let mut p = json!({"type":code,"host":r.name,"data":r.value,"ttl":r.ttl,"lineId":r.line});
    if r.kind == "MX" {
        p["preference"] = json!(r.priority.ok_or(DnsError::Invalid("请填写 MX 优先级"))?)
    }
    if let Some(weight) = r.weight {
        if !matches!(r.kind.as_str(), "A" | "AAAA" | "CNAME") || weight == 0 {
            return Err(DnsError::Invalid(
                "DNSLA 仅支持为 A、AAAA、CNAME 设置正整数权重",
            ));
        }
        p["weight"] = json!(weight);
    }
    Ok(p)
}

#[async_trait]
impl Provider for DnsLa {
    fn spec(&self) -> Spec {
        Spec {
            types: TYPES,
            status: true,
            weight: true,
            note: "自定义权重仅适用于支持该功能的套餐及 A、AAAA、CNAME 记录。",
            ..Spec::new(
                "dnsla",
                "DNSLA",
                vec![
                    Field::text("api_id", "API ID"),
                    Field::secret("api_secret", "API Secret"),
                ],
            )
        }
    }
    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        pages(
            |page, _| async move {
                let data = call(
                    c,
                    "GET",
                    "domainList",
                    json!({"pageIndex":page,"pageSize":PAGE_SIZE}),
                )
                .await?;
                page_of(data, "results", "total")
            },
            |v| {
                Ok(Zone::new(
                    required(&v["id"])?,
                    required(&v["displayDomain"]).or_else(|_| required(&v["domain"]))?,
                ))
            },
        )
        .await
    }
    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let records = pages(
            |page, _| async move {
                let data = call(
                    c,
                    "GET",
                    "recordList",
                    json!({"domainId":z.id,"pageIndex":page,"pageSize":PAGE_SIZE}),
                )
                .await?;
                page_of(data, "results", "total")
            },
            record,
        )
        .await?;
        let catalog = call(c, "GET", "availableLine", json!({"domain":z.name})).await?;
        // A restricted key can read records without the subscription details.
        let min_ttl = call(c, "GET", "dnsMeasures", json!({"id":z.id}))
            .await
            .ok()
            .and_then(|data| number(&data["minTTL"]));
        let mut lines = vec![Line::new("", "默认")];
        for line in array(&catalog)? {
            let id = line_id(&line["id"]);
            if !id.is_empty() {
                lines.push(Line::new(id, required(&line["value"])?));
            }
        }
        Ok(Listing {
            records,
            lines,
            min_ttl,
            ..Default::default()
        })
    }
    async fn apply(&self, c: &Client, z: &Zone, _: &Listing, change: Change<'_>) -> DnsResult<()> {
        match change {
            Change::Create(r) => {
                let mut p = payload(r)?;
                p["domainId"] = json!(z.id);
                let data = call(c, "POST", "record", p).await?;
                required(&data["id"])?;
            }
            Change::Update { before, after } if before.enabled != after.enabled => {
                call(
                    c,
                    "PUT",
                    "recordDisable",
                    json!({"id":before.id,"disable":!after.enabled}),
                )
                .await?;
            }
            Change::Update { before, after } => {
                let mut p = payload(after)?;
                p["id"] = json!(before.id);
                call(c, "PUT", "record", p).await?;
            }
            Change::Delete(r) => {
                call(c, "DELETE", "record", json!({"id":r.id})).await?;
            }
        }
        Ok(())
    }
}
