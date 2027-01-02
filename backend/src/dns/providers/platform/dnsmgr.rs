use super::*;
use std::collections::HashSet;

pub(super) struct DnsMgr;

async fn call(c: &Client, path: &str, mut params: Value) -> DnsResult<Value> {
    let timestamp = utc().timestamp();
    let uid = c.get("uid");
    params["uid"] = json!(uid);
    params["timestamp"] = json!(timestamp);
    params["sign"] = json!(legacy_md5(&format!("{uid}{timestamp}{}", c.get("key"))));
    let url = format!("{}/api/{path}", c.get("endpoint").trim_end_matches('/'));
    let mut data = json_response(c.request("POST", &url).await?.form(&params)).await?;
    if let Some(code) = data.get("code") {
        if code.as_i64().is_some_and(|code| code < 0) {
            return Err(REJECTED);
        }
        check_code(code, 0)?;
        return Ok(data["data"].take());
    }
    if (path == "domain" || path.starts_with("record/data/"))
        && (data.is_array() || (data.get("total").is_some() && data.get("rows").is_some()))
    {
        return Ok(data);
    }
    Err(BAD_REPLY)
}

async fn rows(c: &Client, path: &str, offset: usize) -> DnsResult<(Value, u32)> {
    let data = call(c, path, json!({"offset":offset,"limit":PAGE_SIZE})).await?;
    // Some underlying providers expose all records in a bare JSON array.
    if data.is_array() {
        let total = array(&data)?.len() as u32;
        return Ok((data, total));
    }
    page_of(data, "rows", "total")
}

// HE returns a sliced array without a count. GoEdge reports the length of
// this page as its total. For both, only a short page establishes completion.
async fn sliced(c: &Client, path: &str, cfg: &Value) -> DnsResult<Vec<Record>> {
    let mut records = Vec::new();
    let mut ids = HashSet::new();
    for _ in 0..=MAX_PAGES {
        let (data, _) = rows(c, path, records.len()).await?;
        let page = array(&data)?;
        if page.len() > PAGE_SIZE || records.len() + page.len() > MAX_ITEMS {
            return Err(TOO_MANY);
        }
        for item in page {
            let row = record(item, cfg)?;
            if !ids.insert(row.id.clone()) {
                return Err(BAD_REPLY);
            }
            records.push(row);
        }
        if page.len() < PAGE_SIZE {
            return Ok(records);
        }
    }
    Err(TOO_MANY)
}

// The unfiltered QingCloud endpoint lists hosts. Its RecordId is the FQDN,
// which the upstream delete endpoint treats as a request to erase the host.
// Only the detail endpoint returns identifiers for individual values.
async fn qingcloud(c: &Client, z: &Zone, path: &str, cfg: &Value) -> DnsResult<Vec<Record>> {
    let hosts = pages(
        |_, offset| rows(c, path, offset),
        |v| {
            let host = required(&v["RecordId"])?;
            if !v["Type"].is_null()
                || !v["Value"].is_null()
                || !z
                    .fqdn(&relative(&v["Name"])?)
                    .eq_ignore_ascii_case(host.trim_end_matches('.'))
            {
                return Err(BAD_REPLY);
            }
            Ok(host)
        },
    )
    .await?;
    let mut result = Vec::new();
    for batch in hosts.chunks(4) {
        let responses = futures_util::future::try_join_all(batch.iter().map(|host| {
            call(
                c,
                path,
                json!({"offset":0,"limit":PAGE_SIZE,"subdomain":host}),
            )
        }))
        .await?;
        for (host, data) in batch.iter().zip(responses) {
            let page = array(if data.is_array() {
                &data
            } else {
                &data["rows"]
            })?;
            if page.is_empty() || number(&data["total"]).is_some_and(|n| n as usize > page.len()) {
                return Err(BAD_REPLY);
            }
            if result.len() + page.len() > MAX_ITEMS {
                return Err(TOO_MANY);
            }
            for item in page {
                let mut r = record(item, cfg)?;
                let Some((set, value)) = r.id.split_once('_') else {
                    return Err(BAD_REPLY);
                };
                if !z
                    .fqdn(&r.name)
                    .eq_ignore_ascii_case(host.trim_end_matches('.'))
                    || r.id.contains('.')
                    || set.is_empty()
                    || value.is_empty()
                    || value.contains('_')
                {
                    return Err(BAD_REPLY);
                }
                r.meta = json!({"id":set, "mode":number(&item["Mode"])});
                r.readonly |= !matches!(number(&item["Mode"]), Some(1 | 3));
                if number(&item["Mode"]) == Some(3) {
                    r.weight = Some(r.weight.unwrap_or(0));
                }
                result.push(r);
            }
        }
    }
    Ok(result)
}

fn record(v: &Value, config: &Value) -> DnsResult<Record> {
    let kind = required(&v["Type"])?.to_ascii_uppercase();
    let id = required(&v["RecordId"])?;
    let backend = config["type"].as_str().ok_or(BAD_REPLY)?;
    let enabled = flag(&v["Status"])?;
    let weight = number(&v["Weight"]);
    let mut readonly = !TYPES.contains(&kind.as_str())
        || id == "0"
        || backend == "cloudflare" && !enabled
        || backend == "tencenteo" && weight == Some(0);
    let (value, priority) = if v["Value"].is_array() {
        // Remote Huawei exposes a single ID for an entire value array.
        // Treat it as a unit and never send an array back as a scalar.
        readonly = true;
        (v["Value"].to_string(), None)
    } else if readonly && (text(&v["Value"]).is_empty() || matches!(kind.as_str(), "APP" | "FWD")) {
        ("服务商管理的记录".into(), None)
    } else {
        (required(&v["Value"])?, priority(&kind, &v["MX"])?)
    };
    Ok(Record {
        id,
        name: relative(&v["Name"])?,
        value,
        line: text(&v["Line"]),
        ttl: number(&v["TTL"]).ok_or(BAD_REPLY)?,
        priority,
        weight,
        remark: text(&v["Remark"]),
        enabled,
        readonly,
        kind,
        ..Default::default()
    })
}

fn fields(r: &Record, cfg: &Value) -> Value {
    let mut v = json!({
        "name": r.name,
        "type": r.kind,
        "value": r.value,
        "line": r.line,
        "ttl": r.ttl,
        "remark": r.remark,
    });
    if let Some(priority) = r.priority {
        v["mx"] = json!(priority)
    }
    if let Some(weight) = r.weight
        && flag(&cfg["weight"]) == Ok(true)
    {
        v["weight"] = json!(weight)
    }
    if cfg["type"] == "qingcloud" {
        v["mode"] = json!(if r.weight.is_some() { 3 } else { 1 });
    }
    v
}

#[async_trait]
impl Provider for DnsMgr {
    fn spec(&self) -> Spec {
        Spec {
            types: TYPES,
            min_ttl: 1,
            status: true,
            weight: true,
            remark: true,
            note: "连接另一台彩虹聚合 DNS 实例，填写站点根地址。可用线路、启停和备注由远端平台决定。",
            ..Spec::new(
                "dnsmgr",
                "彩虹聚合 DNS",
                vec![
                    Field::text("endpoint", "站点地址"),
                    Field::text("uid", "用户 ID"),
                    Field::secret("key", "API 密钥"),
                ],
            )
        }
    }
    fn capabilities(&self, listing: &Listing) -> Spec {
        let cfg = &listing.meta;
        let mut spec = self.spec();
        let key = listing.backend(spec.key);
        let native = provider(key).ok().map(|p| p.spec());
        spec.status = flag(&cfg["status"]) == Ok(true) && !matches!(key, "cloudflare" | "dnsmgr");
        spec.weight = flag(&cfg["weight"]) == Ok(true);
        spec.remark = matches!(number(&cfg["remark"]), Some(1 | 2));
        if let Some(target) = native.as_ref() {
            spec.scope = target.scope;
        }
        if matches!(key, "dynadot" | "dnsmgr") || native.is_none() {
            // The panel omits unsupported Dynadot entries when listing an
            // entire zone. Its response cannot prove that replacement is safe.
            spec.types = &[];
            spec.note = "远端平台无法确认完整写入范围，仅支持查看。请直接接入目标服务商进行修改。";
        } else if key == "huawei" {
            spec.types = &[];
            spec.note = "远端华为云返回整组记录，仅支持查看。请直接接入华为云进行单条修改。";
        } else if number(&cfg["remark"]) == Some(1) {
            spec.note = "远端平台仅允许单独修改已有记录的备注。";
        }
        spec
    }
    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        pages(
            |_, offset| rows(c, "domain", offset),
            |v| {
                let id = numeric_id(&required(&v["id"])?)?;
                let mut zone = Zone::new(id.to_string(), required(&v["name"])?);
                zone.count = number(&v["recordcount"]);
                Ok(zone)
            },
        )
        .await
    }
    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let id = numeric_id(&z.id)?;
        // Request metadata first: the listing endpoint can return a misleading
        // empty page after the remote account loses access.
        let info = call(c, &format!("domain/{id}"), json!({"loginurl":0})).await?;
        let name = required(&info["name"])?;
        let ascii = idna::domain_to_ascii(name.trim_end_matches('.')).map_err(|_| BAD_REPLY)?;
        if numeric_id(&required(&info["id"])?)? != id || !ascii.eq_ignore_ascii_case(&z.name) {
            return Err(BAD_REPLY);
        }
        let mut lines = Vec::new();
        for line in array(&info["recordLine"])? {
            lines.push(Line::new(text(&line["id"]), required(&line["name"])?));
        }
        lines.sort_by_key(|l| !matches!(l.id.as_str(), "default" | "Default" | "" | "0" | "-1"));
        let cfg = &info["config"];
        let path = format!("record/data/{id}");
        let records = match cfg["type"].as_str().ok_or(BAD_REPLY)? {
            "henet" | "goedge" => sliced(c, &path, cfg).await?,
            "qingcloud" => qingcloud(c, z, &path, cfg).await?,
            _ => pages(|_, offset| rows(c, &path, offset), |v| record(v, cfg)).await?,
        };
        let meta = json!({
            "type": cfg["type"],
            "status": cfg["status"],
            "weight": cfg["weight"],
            "remark": cfg["remark"],
            "binding": sha256(json!([id, ascii, info["aid"], info["thirdid"], cfg["type"],
                cfg["status"], cfg["weight"], cfg["remark"]]).to_string()),
        });
        Ok(Listing {
            records,
            lines,
            min_ttl: number(&info["minTTL"]),
            meta,
        })
    }
    async fn apply(
        &self,
        c: &Client,
        z: &Zone,
        current: &Listing,
        change: Change<'_>,
    ) -> DnsResult<()> {
        let cfg = &current.meta;
        let mode = number(&cfg["remark"]);
        let (op, p) = match change {
            Change::Create(r) => {
                if !r.remark.is_empty() && matches!(mode, Some(0 | 1)) {
                    return Err(DnsError::Invalid("远端平台不支持新增时设置备注"));
                }
                ("add", fields(r, cfg))
            }
            Change::Update { before, after } if before.enabled != after.enabled => {
                // The upstream Cloudflare adapter simulates pause by renaming
                // DNS records. Never expose that as an actual status change.
                if flag(&cfg["status"]) != Ok(true)
                    || matches!(cfg["type"].as_str(), None | Some("cloudflare" | "dnsmgr"))
                {
                    return Err(DnsError::Invalid("远端平台未提供原生启停"));
                }
                (
                    "status",
                    json!({"recordid":before.id,"status":u8::from(after.enabled)}),
                )
            }
            Change::Update { before, after }
                if before.remark != after.remark && mode == Some(1) =>
            {
                let mut expected = before.clone();
                expected.remark.clone_from(&after.remark);
                if &expected != after {
                    return Err(DnsError::Invalid("该远端平台的备注需单独修改"));
                }
                (
                    "remark",
                    json!({"recordid":before.id,"remark":after.remark}),
                )
            }
            Change::Update { before, after } => {
                if before.remark != after.remark && mode == Some(0) {
                    return Err(DnsError::Invalid("远端平台不支持备注"));
                }
                let mut data = fields(after, cfg);
                data["recordid"] = json!(before.id);
                ("update", data)
            }
            Change::Delete(r) => ("delete", json!({"recordid":r.id})),
        };
        if p.get("weight").is_some() && cfg["weight"] == false {
            return Err(DnsError::Invalid("远端平台不支持设置权重"));
        }
        let path = format!("record/{op}/{}", numeric_id(&z.id)?);
        call(c, &path, p).await?;
        Ok(())
    }
}
