use super::*;
use crate::dns::transport::west_json;

pub(super) struct West;

const SUPPORTED: &[&str] = &["A", "AAAA", "CNAME", "MX", "TXT", "SRV"];

async fn call(c: &Client, action: &str, mut params: Value) -> DnsResult<Value> {
    let time = utc().timestamp_millis();
    let user = c.get("username");
    let token = legacy_md5(&format!("{user}{}{time}", c.get("api_password")));
    params["username"] = json!(user);
    params["time"] = json!(time);
    params["token"] = json!(token);
    let url = format!("https://api.west.cn/api/v2/domain/?act={action}");
    let req = if action == "getdomains" {
        c.request("GET", &url).await?.query(&params)
    } else {
        c.request("POST", &url).await?.form(&params)
    };
    let mut res = west_json(req).await?;
    check_code(&res["result"], 200)?;
    Ok(res["data"].take())
}

fn record(v: &Value) -> DnsResult<Record> {
    let kind = required(&v["type"])?.to_ascii_uppercase();
    Ok(Record {
        id: required(&v["id"])?,
        name: relative(&v["item"])?,
        ttl: number(&v["ttl"]).ok_or(BAD_REPLY)?,
        priority: priority(&kind, &v["level"])?,
        value: required(&v["value"])?,
        line: text(&v["line"]),
        enabled: !flag(&v["pause"])?,
        readonly: !SUPPORTED.contains(&kind.as_str()),
        kind,
        ..Default::default()
    })
}

#[async_trait]
impl Provider for West {
    fn spec(&self) -> Spec {
        Spec {
            status: true,
            types: SUPPORTED,
            note: "使用西部数码 API 密码。已有记录只支持修改记录值或 TTL，以及单独启停。",
            ..Spec::new(
                "west",
                "西部数码",
                vec![
                    Field::text("username", "用户名"),
                    Field::secret("api_password", "API 密码"),
                ],
            )
        }
    }
    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        pages(
            |page, _| async move {
                let data = call(c, "getdomains", json!({"page":page,"limit":PAGE_SIZE})).await?;
                page_of(data, "items", "total")
            },
            |v| {
                let name = required(&v["domain"])?;
                Ok(Zone::new(&name, &name))
            },
        )
        .await
    }
    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let records = pages(
            |page, _| async move {
                let data = call(
                    c,
                    "getdnsrecord",
                    json!({"domain":z.name,"pageno":page,"limit":PAGE_SIZE}),
                )
                .await?;
                page_of(data, "items", "total")
            },
            record,
        )
        .await?;
        Ok(Listing {
            records,
            lines: vec![
                Line::new("", "默认"),
                Line::new("LTEL", "电信"),
                Line::new("LCNC", "联通"),
                Line::new("LMOB", "移动"),
                Line::new("LEDU", "教育网"),
                Line::new("LSEO", "搜索引擎"),
                Line::new("LFOR", "境外"),
            ],
            ..Default::default()
        })
    }
    async fn apply(&self, c: &Client, z: &Zone, _: &Listing, change: Change<'_>) -> DnsResult<()> {
        let (action, mut params) = match change {
            Change::Create(r) => {
                let level = r.priority.unwrap_or(10);
                if !(1..=100).contains(&level) {
                    return Err(DnsError::Invalid("西部数码优先级范围为 1 至 100"));
                }
                (
                    "adddnsrecord",
                    json!({"type":r.kind,"host":r.name,"line":r.line,"value":r.value,"level":level,"ttl":r.ttl}),
                )
            }
            Change::Update { before, after } if before.enabled != after.enabled => (
                "pause",
                json!({"id":before.id,"val":u8::from(!after.enabled)}),
            ),
            Change::Update { before, after } => {
                if before.name != after.name
                    || before.kind != after.kind
                    || before.line != after.line
                    || before.priority != after.priority
                {
                    return Err(DnsError::Invalid("西部数码仅支持修改解析值或 TTL"));
                }
                (
                    "moddnsrecord",
                    json!({"id":before.id,"value":after.value,"ttl":after.ttl}),
                )
            }
            Change::Delete(r) => ("deldnsrecord", json!({"id":r.id})),
        };
        if number(&params["ttl"]).is_some_and(|n| n > 86400) {
            return Err(DnsError::Invalid("西部数码 TTL 最大 86400 秒"));
        }
        params["domain"] = json!(z.name);
        call(c, action, params).await?;
        Ok(())
    }
}
