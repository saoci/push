use super::*;
use std::collections::BTreeMap;

pub(super) struct Bt;

const SUPPORTED: &[&str] = &["A", "AAAA", "CNAME", "MX", "TXT", "NS", "SRV"];

async fn call(c: &Client, operation: &str, params: Value) -> DnsResult<Value> {
    let path = format!("/api/v1/dns/{operation}");
    let url = format!("https://dmp.bt.cn{path}");
    let account = c.get("account_id");
    let time = utc().timestamp().to_string();
    let body = params.to_string();
    let message = format!("{account}\n{time}\nPOST\n{path}\n{body}");
    let signature = hex::encode(hmac256(c.get("secret_key"), message));
    let req = c
        .request("POST", &url)
        .await?
        .header("X-Account-ID", account)
        .header("X-Access-Key", c.get("access_key"))
        .header("X-Timestamp", time)
        .header("X-Signature", signature)
        .header("Content-Type", "application/json")
        .body(body);
    let mut res = json_response(req).await?;
    check_code(&res["code"], 0)?;
    Ok(res["data"].take())
}

// A registered domain and an external domain can have the same local ID.
// Their namespace (domain_type) is part of the identity for every operation.
fn ids(z: &Zone) -> DnsResult<(u64, u64)> {
    let (id, kind) = z.id.split_once('|').ok_or(BAD_REPLY)?;
    Ok((numeric_id(id)?, numeric_id(kind)?))
}

fn record(v: &Value) -> DnsResult<Record> {
    let kind = required(&v["type"])?.to_ascii_uppercase();
    Ok(Record {
        id: required(&v["record_id"])?,
        name: relative(&v["record"])?,
        ttl: number(&v["TTL"]).ok_or(BAD_REPLY)?,
        priority: priority(&kind, &v["MX"])?,
        weight: if kind == "MX" { None } else { number(&v["MX"]) },
        value: required(&v["value"])?,
        line: required(&v["viewID"])?,
        enabled: !flag(&v["state"])?,
        readonly: !SUPPORTED.contains(&kind.as_str()),
        remark: text(&v["remark"]),
        kind,
        ..Default::default()
    })
}

fn add_views(catalog: &mut BTreeMap<String, String>, rows: &Value) {
    let Some(rows) = rows.as_array() else { return };
    for row in rows {
        if flag(&row["free"]) == Ok(true)
            && let (Some(id), Some(name)) = (number(&row["viewId"]), row["name"].as_str())
        {
            catalog.insert(id.to_string(), name.to_owned());
        }
        add_views(catalog, &row["children"]);
    }
}

fn fields(r: &Record) -> DnsResult<Value> {
    let view = r
        .line
        .parse::<u32>()
        .map_err(|_| DnsError::Invalid("宝塔解析线路无效"))?;
    let mx = if r.kind == "MX" {
        u32::from(r.priority.ok_or(DnsError::Invalid("请填写 MX 优先级"))?)
    } else {
        r.weight.unwrap_or(1)
    };
    Ok(
        json!({"record":r.name,"type":r.kind,"value":r.value,"ttl":r.ttl,"mx":mx,
        "view_id":view,"remark":r.remark}),
    )
}

#[async_trait]
impl Provider for Bt {
    fn spec(&self) -> Spec {
        Spec {
            min_ttl: 300,
            status: true,
            weight: true,
            remark: true,
            types: SUPPORTED,
            note: "使用宝塔域名 API 凭据。MX 使用优先级，其他类型使用权重。",
            ..Spec::new(
                "bt",
                "宝塔域名",
                vec![
                    Field::text("account_id", "账号 ID"),
                    Field::text("access_key", "Access Key"),
                    Field::secret("secret_key", "Secret Key"),
                ],
            )
        }
    }
    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        pages(
            |page, _| async move {
                let data =
                    call(c, "manage/list_domains", json!({"p":page,"rows":PAGE_SIZE})).await?;
                page_of(data, "data", "total")
            },
            |v| {
                let id = format!(
                    "{}|{}",
                    required(&v["local_id"])?,
                    required(&v["domain_type"])?
                );
                let mut z = Zone::new(id, required(&v["full_domain"])?);
                ids(&z)?;
                z.count = number(&v["record_count"]);
                Ok(z)
            },
        )
        .await
    }
    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let (id, kind) = ids(z)?;
        let records = pages(
            |page, _| async move {
                let data = call(
                    c,
                    "record/list",
                    json!({"p":page,"rows":PAGE_SIZE,"domain_id":id,"domain_type":kind}),
                )
                .await?;
                page_of(data, "data", "count")
            },
            record,
        )
        .await?;
        // get_views is absent on older API deployments. Keep the routes of all
        // existing records selectable even if paid views are not advertised.
        let mut catalog = BTreeMap::from([("0".into(), "默认".into())]);
        if let Ok(views) = call(c, "record/get_views", json!({})).await {
            add_views(&mut catalog, &views);
        }
        for row in &records {
            catalog
                .entry(row.line.clone())
                .or_insert_with(|| format!("线路 {}", row.line));
        }
        let lines = catalog
            .into_iter()
            .map(|(id, name)| Line::new(id, name))
            .collect();
        Ok(Listing {
            records,
            lines,
            ..Default::default()
        })
    }
    async fn apply(&self, c: &Client, z: &Zone, _: &Listing, change: Change<'_>) -> DnsResult<()> {
        let (id, kind) = ids(z)?;
        let (action, mut data) = match change {
            Change::Create(r) => ("record/create", fields(r)?),
            Change::Update { before, after } if before.enabled != after.enabled => (
                if after.enabled {
                    "record/start"
                } else {
                    "record/pause"
                },
                json!({"record_id":numeric_id(&before.id)?}),
            ),
            Change::Update { before, after } => {
                let mut p = fields(after)?;
                p["record_id"] = json!(numeric_id(&before.id)?);
                ("record/update", p)
            }
            Change::Delete(r) => ("record/delete", json!({"record_id":numeric_id(&r.id)?})),
        };
        data["domain_id"] = json!(id);
        data["domain_type"] = json!(kind);
        call(c, action, data).await?;
        Ok(())
    }
}
