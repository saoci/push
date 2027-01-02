use super::*;

pub(super) struct Volcengine;

async fn call(c: &Client, action: &str, params: Value) -> DnsResult<Value> {
    let now = utc();
    let timestamp = now.format("%Y%m%dT%H%M%SZ").to_string();
    let read = action.starts_with("List") || action.starts_with("Query");
    let mut query = json!({"Action":action,"Version":"2018-08-01"});
    if read {
        for (k, v) in params.as_object().ok_or(BAD_REPLY)? {
            query[k] = v.clone();
        }
    }
    let mut req = Request::new(
        if read { "GET" } else { "POST" },
        "dns.volcengineapi.com",
        "/",
        &query,
    );
    if !read {
        req.json(&params);
    }
    req.header("x-date", &timestamp);
    req.header("x-content-sha256", req.body_hash());
    let auth = req.scoped(
        "HMAC-SHA256",
        c.get("access_key_id"),
        c.get("access_key_secret"),
        &timestamp,
        &format!("{}/cn-north-1/DNS/request", now.format("%Y%m%d")),
    );
    let mut reply = json_response(req.build(c, auth).await?).await?;
    let meta = &reply["ResponseMetadata"];
    if !meta["Error"].is_null() {
        return Err(api_error(&meta["Error"]["Code"]));
    }
    required(&meta["RequestId"])?;
    if !meta["Action"].is_null() && meta["Action"] != action {
        return Err(BAD_REPLY);
    }
    Ok(reply["Result"].take())
}

fn record(row: &Value) -> DnsResult<Record> {
    let kind = required(&row["Type"])?;
    let name = required(&row["Host"])?.to_ascii_lowercase();
    let mut value = required(&row["Value"])?;
    let mut priority = None;
    if kind == "MX" {
        let (p, target) = value.split_once(char::is_whitespace).ok_or(BAD_REPLY)?;
        priority = Some(p.parse::<u16>().map_err(|_| BAD_REPLY)?);
        value = target.trim_start().to_owned();
    }
    Ok(Record {
        id: required(&row["RecordID"])?,
        readonly: !COMMON.contains(&kind.as_str()) || kind == "NS" && name == "@",
        kind,
        name,
        value,
        priority,
        line: required(&row["Line"])?,
        ttl: number(&row["TTL"]).ok_or(BAD_REPLY)?,
        enabled: row["Enable"].as_bool().ok_or(BAD_REPLY)?,
        weight: number(&row["Weight"]).filter(|w| *w > 0),
        remark: text(&row["Remark"]),
        ..Default::default()
    })
}

async fn lines(c: &Client, zid: u64) -> Vec<Line> {
    let mut lines = vec![Line::new("default", "默认")];
    if let Ok(rows) = pages("/Lines", "/TotalCount", "Value", |page, _| async move {
        call(
            c,
            "ListLines",
            json!({"PageNumber":page,"PageSize":2000,"ZID":zid}),
        )
        .await
    })
    .await
    {
        for row in rows {
            lines.push(Line::new(text(&row["Value"]), text(&row["Name"])));
        }
    }
    if let Ok(rows) = pages(
        "/CustomerLines",
        "/TotalCount",
        "Line",
        |page, _| async move {
            call(
                c,
                "ListCustomLines",
                json!({"PageNumber":page,"PageSize":PAGE_SIZE}),
            )
            .await
        },
    )
    .await
    {
        for row in rows {
            lines.push(Line::new(text(&row["Line"]), text(&row["NameCN"])));
        }
    }
    lines
}

#[async_trait]
impl Provider for Volcengine {
    fn spec(&self) -> Spec {
        Spec {
            types: COMMON,
            min_ttl: 1,
            remark: true,
            weight: true,
            status: true,
            note: "仅开启负载均衡的记录集会使用权重。TTL 下限由套餐决定。",
            ..Spec::new("huoshan", "火山引擎 DNS", access_keys("Secret Access Key"))
        }
    }
    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        pages("/Zones", "/Total", "ZID", |page, _| async move {
            call(
                c,
                "ListZones",
                json!({"PageSize":PAGE_SIZE,"PageNumber":page}),
            )
            .await
        })
        .await?
        .iter()
        .map(|r| zone(r, "ZID", "ZoneName", "RecordCount"))
        .collect()
    }
    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let zid = numeric_id(&z.id)?;
        let records = pages(
            "/Records",
            "/TotalCount",
            "RecordID",
            |page, _| async move {
                call(
                    c,
                    "ListRecords",
                    json!({"PageNumber":page,"PageSize":PAGE_SIZE,"ZID":zid}),
                )
                .await
            },
        )
        .await?
        .iter()
        .map(record)
        .collect::<DnsResult<Vec<_>>>()?;
        let min_ttl = call(c, "QueryZone", json!({"ZID":zid}))
            .await
            .ok()
            .and_then(|info| match info["TradeCode"].as_str()? {
                "free_inner" => Some(600),
                "professional_inner" => Some(300),
                "enterprise_inner" => Some(60),
                "ultimate_inner" | "ultimate_exclusive_inner" => Some(1),
                _ => None,
            });
        Ok(listing(records, lines(c, zid).await, min_ttl))
    }
    async fn apply(&self, c: &Client, z: &Zone, _: &Listing, change: Change<'_>) -> DnsResult<()> {
        let (action, mut params, r) = match change {
            Change::Create(r) => ("CreateRecord", json!({"ZID":numeric_id(&z.id)?}), r),
            Change::Update { before, after } if before.enabled != after.enabled => {
                let result = call(
                    c,
                    "UpdateRecordStatus",
                    json!({"RecordID":before.id,"Enable":after.enabled}),
                )
                .await?;
                required(&result["RecordID"])?;
                return Ok(());
            }
            Change::Update { before, after } => {
                ("UpdateRecord", json!({"RecordID":before.id}), after)
            }
            Change::Delete(r) => {
                call(c, "DeleteRecord", json!({"RecordID":r.id})).await?;
                return Ok(());
            }
        };
        if r.ttl > 86400 || r.weight.is_some_and(|w| !(1..=100).contains(&w)) {
            return Err(DnsError::Invalid(
                "火山引擎 TTL 最大为 86400 秒，权重为 1 至 100",
            ));
        }
        params["Host"] = json!(r.name);
        params["Type"] = json!(r.kind);
        params["Value"] = if let Some(priority) = r.priority {
            json!(format!("{priority} {}", r.value))
        } else {
            json!(r.value)
        };
        params["Line"] = json!(r.line);
        params["TTL"] = json!(r.ttl);
        params["Remark"] = json!(r.remark);
        if let Some(weight) = r.weight {
            params["Weight"] = json!(weight);
        }
        let result = call(c, action, params).await?;
        required(&result["RecordID"])?;
        Ok(())
    }
}
