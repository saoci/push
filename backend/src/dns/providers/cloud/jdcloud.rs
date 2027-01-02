//! JDcloud domainservice v2. Resource record IDs and domain IDs are distinct.
use super::*;

pub(super) struct JdCloud;

const ROOT: &str = "/v2/regions/cn-north-1/domain";
const TYPES: &[&str] = &["A", "AAAA", "CNAME", "MX", "TXT", "NS", "SRV"];
const ALGORITHM: &str = "JDCLOUD2-HMAC-SHA256";

async fn call(c: &Client, method: &'static str, path: &str, params: Value) -> DnsResult<Value> {
    let now = utc();
    let timestamp = now.format("%Y%m%dT%H%M%SZ").to_string();
    let query = if method == "GET" {
        &params
    } else {
        &Value::Null
    };
    let mut req = Request::new(method, "domainservice.jdcloud-api.com", path, query);
    if matches!(method, "POST" | "PUT") {
        req.json(&params);
    }
    req.header("x-jdcloud-algorithm", ALGORITHM);
    req.header("x-jdcloud-date", &timestamp);
    req.header("x-jdcloud-nonce", uuid::Uuid::new_v4().simple());
    let auth = req.scoped(
        ALGORITHM,
        c.get("access_key_id"),
        &format!("JDCLOUD2{}", c.get("access_key_secret")),
        &timestamp,
        &format!(
            "{}/cn-north-1/domainservice/jdcloud2_request",
            now.format("%Y%m%d")
        ),
    );
    let mut reply = json_response(req.build(c, auth).await?).await?;
    if !reply["error"].is_null() {
        return Err(api_error(&reply["error"]["status"]));
    }
    required(&reply["requestId"])?;
    if method == "GET" && !reply["result"].is_object() {
        return Err(BAD_REPLY);
    }
    Ok(reply["result"].take())
}

fn record(row: &Value) -> DnsResult<Record> {
    let kind = required(&row["type"])?;
    let name = required(&row["hostRecord"])?.to_ascii_lowercase();
    let mut value = required(&row["hostValue"])?;
    // viewValue contains an ancestry path. Writes take only its terminal ID.
    let line = required(
        row["viewValue"]
            .as_array()
            .and_then(|items| items.last())
            .ok_or(BAD_REPLY)?,
    )?;
    let mut weight = number(&row["weight"]);
    if kind == "SRV" {
        value = format!(
            "{} {} {} {value}",
            required(&row["mxPriority"])?,
            required(&row["weight"])?,
            required(&row["port"])?
        );
    }
    if !matches!(kind.as_str(), "A" | "AAAA" | "CNAME") {
        weight = None;
    }
    let state = required(&row["resolvingStatus"])?;
    Ok(Record {
        id: required(&row["id"])?,
        priority: mx(&kind, &row["mxPriority"])?,
        readonly: !matches!(state.as_str(), "2" | "4")
            || !TYPES.contains(&kind.as_str())
            || kind == "NS" && name == "@"
            || row["jcloudRes"] == true,
        name,
        kind,
        value,
        line,
        weight,
        enabled: state == "2",
        ttl: number(&row["ttl"]).ok_or(BAD_REPLY)?,
        ..Default::default()
    })
}

fn views(data: &Value, lines: &mut Vec<Line>) {
    if let Some(list) = data.as_array() {
        for node in list {
            if node["disabled"] == true {
                continue;
            }
            if node["viewName"] != ""
                && let (Ok(id), Ok(name)) = (required(&node["value"]), required(&node["label"]))
            {
                lines.push(Line::new(id, name));
            }
            views(&node["children"], lines);
        }
    }
}

fn payload(r: &Record) -> DnsResult<Value> {
    let view = r
        .line
        .parse::<i64>()
        .map_err(|_| DnsError::Invalid("京东云线路无效"))?;
    let mut req =
        json!({"hostRecord":r.name,"type":r.kind,"hostValue":r.value,"viewValue":view,"ttl":r.ttl});
    if let Some(p) = r.priority {
        req["mxPriority"] = json!(p);
    }
    if let Some(weight) = r.weight {
        if weight > 100
            || !matches!(r.kind.as_str(), "A" | "AAAA" | "CNAME")
            || weight == 0 && r.kind == "CNAME"
        {
            return Err(DnsError::Invalid(
                "京东云 A 和 AAAA 权重为 0 至 100，CNAME 权重为 1 至 100",
            ));
        }
        req["weight"] = json!(weight);
    }
    if r.kind == "SRV" {
        let (priority, weight, port, target) = srv(&r.value)?;
        req["mxPriority"] = json!(priority);
        req["weight"] = json!(weight);
        req["port"] = json!(port);
        req["hostValue"] = json!(target);
    }
    Ok(req)
}

#[async_trait]
impl Provider for JdCloud {
    fn spec(&self) -> Spec {
        Spec {
            types: TYPES,
            status: true,
            weight: true,
            min_ttl: 1,
            note: "京东云资源关联记录为只读。SRV 的权重写在记录值中。",
            ..Spec::new("jdcloud", "京东云 DNS", access_keys("AccessKey Secret"))
        }
    }
    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        pages("/dataList", "/totalCount", "id", |page, _| async move {
            call(
                c,
                "GET",
                ROOT,
                json!({"pageNumber":page,"pageSize":PAGE_SIZE}),
            )
            .await
        })
        .await?
        .iter()
        .map(|r| zone(r, "id", "domainName", "recordCount"))
        .collect()
    }
    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let base = format!("{ROOT}/{}", numeric_id(&z.id)?);
        let path = &format!("{base}/ResourceRecord");
        let rows = pages("/dataList", "/totalCount", "id", |page, _| async move {
            call(c, "GET", path, json!({"pageNumber":page,"pageSize":99})).await
        })
        .await?;
        let records = rows.iter().map(record).collect::<DnsResult<Vec<_>>>()?;
        let mut lines = vec![Line::new("-1", "默认")];
        if let Ok(info) = call(
            c,
            "GET",
            ROOT,
            json!({"domainId":z.id,"pageNumber":1,"pageSize":1}),
        )
        .await
            && let Some(pack) = number(&info["dataList"][0]["packId"])
            && let Ok(tree) = call(
                c,
                "GET",
                &format!("{base}/viewTree"),
                json!({"viewId":0,"packId":pack}),
            )
            .await
        {
            views(&tree["data"], &mut lines);
        }
        for (row, r) in rows.iter().zip(&records) {
            if let Ok(name) = required(&row["viewName"]) {
                lines.push(Line::new(&r.line, name));
            }
        }
        Ok(listing(records, lines, None))
    }
    async fn apply(&self, c: &Client, z: &Zone, _: &Listing, change: Change<'_>) -> DnsResult<()> {
        let path = format!("{ROOT}/{}/ResourceRecord", numeric_id(&z.id)?);
        match change {
            Change::Delete(r) => {
                call(
                    c,
                    "DELETE",
                    &format!("{path}/{}", numeric_id(&r.id)?),
                    Value::Null,
                )
                .await?;
            }
            Change::Update { before, after } => {
                let path = format!("{path}/{}", numeric_id(&before.id)?);
                if before.enabled != after.enabled {
                    let action = if after.enabled { "enable" } else { "disable" };
                    call(
                        c,
                        "PUT",
                        &format!("{path}/status"),
                        json!({"action":action}),
                    )
                    .await?;
                } else {
                    let mut req = payload(after)?;
                    req["domainName"] = json!(z.name);
                    call(c, "PUT", &path, json!({"req":req})).await?;
                }
            }
            Change::Create(r) => {
                let result = call(c, "POST", &path, json!({"req":payload(r)?})).await?;
                required(&result["dataList"]["id"])?;
            }
        }
        Ok(())
    }
}
