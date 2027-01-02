use super::*;

pub(super) struct DnsPod;
pub(super) struct EdgeOne;

impl DnsPod {
    async fn call(c: &Client, action: &str, body: Value) -> DnsResult<Value> {
        call(
            c,
            "dnspod.tencentcloudapi.com",
            "dnspod",
            "2021-03-23",
            action,
            body,
        )
        .await
    }
}

impl EdgeOne {
    async fn call(c: &Client, action: &str, body: Value) -> DnsResult<Value> {
        let host = match c.get("site_type") {
            "cn" | "" => "teo.tencentcloudapi.com",
            "intl" => "teo.intl.tencentcloudapi.com",
            _ => return Err(DnsError::Invalid("EdgeOne 接入点无效")),
        };
        call(c, host, "teo", "2022-09-01", action, body).await
    }
}

fn fields() -> Vec<Field> {
    vec![
        Field::text("secret_id", "SecretId"),
        Field::secret("secret_key", "SecretKey"),
    ]
}

// TC3 canonicalizes X-TC-Action to lowercase while the wire representation
// preserves operation names such as CreateDnsRecord.
async fn call(
    c: &Client,
    host: &'static str,
    service: &str,
    version: &str,
    action: &str,
    body: Value,
) -> DnsResult<Value> {
    let now = utc();
    let mut req = Request::new("POST", host, "/", &Value::Null);
    req.json(&body);
    req.header("content-type", "application/json; charset=utf-8");
    req.header("x-tc-action", action.to_ascii_lowercase());
    let auth = req.scoped(
        "TC3-HMAC-SHA256",
        c.get("secret_id"),
        &format!("TC3{}", c.get("secret_key")),
        &now.timestamp().to_string(),
        &format!("{}/{service}/tc3_request", now.format("%Y-%m-%d")),
    );
    req.header("x-tc-action", action);
    req.header("x-tc-timestamp", now.timestamp());
    req.header("x-tc-version", version);
    let mut reply = json_response(req.build(c, auth).await?).await?;
    let response = reply.get_mut("Response").ok_or(BAD_REPLY)?.take();
    if !response["Error"].is_null() {
        let code = &response["Error"]["Code"];
        return match (action, code.as_str()) {
            ("DescribeDomainList", Some("ResourceNotFound.NoDataOfDomain")) => {
                Ok(json!({"DomainCountInfo":{"DomainTotal":0}}))
            }
            ("DescribeRecordList", Some("ResourceNotFound.NoDataOfRecord")) => {
                Ok(json!({"RecordCountInfo":{"TotalCount":0}}))
            }
            _ => Err(api_error(code)),
        };
    }
    required(&response["RequestId"])?;
    Ok(response)
}

fn dns_lines(nodes: &Value, lines: &mut Vec<Line>) {
    if let Some(nodes) = nodes.as_array() {
        for item in nodes {
            if item["Useful"] == true
                && let (Ok(id), Ok(name)) = (required(&item["LineId"]), required(&item["LineName"]))
            {
                lines.push(Line::new(id, name));
            }
            dns_lines(&item["SubGroup"], lines);
        }
    }
}

fn pod_record(row: &Value) -> DnsResult<Record> {
    let kind = required(&row["Type"])?;
    let name = required(&row["Name"])?.to_ascii_lowercase();
    Ok(Record {
        id: required(&row["RecordId"])?,
        priority: mx(&kind, &row["MX"])?,
        readonly: row["DefaultNS"] == true
            || !COMMON.contains(&kind.as_str())
            || kind == "NS" && name == "@",
        name,
        kind,
        line: required(&row["LineId"])?,
        ttl: number(&row["TTL"]).ok_or(BAD_REPLY)?,
        value: required(&row["Value"])?,
        enabled: status(&row["Status"])?,
        weight: number(&row["Weight"]).filter(|w| *w > 0),
        remark: text(&row["Remark"]),
        ..Default::default()
    })
}

#[async_trait]
impl Provider for DnsPod {
    fn spec(&self) -> Spec {
        Spec {
            types: COMMON,
            status: true,
            remark: true,
            weight: true,
            min_ttl: 1,
            note: "使用腾讯云 API 密钥。线路和最低 TTL 取决于域名套餐。",
            ..Spec::new("dnspod", "腾讯云 DNSPod", fields())
        }
    }
    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        pages(
            "/DomainList",
            "/DomainCountInfo/DomainTotal",
            "DomainId",
            |_, offset| async move {
                Self::call(
                    c,
                    "DescribeDomainList",
                    json!({"Offset":offset,"Limit":PAGE_SIZE}),
                )
                .await
            },
        )
        .await?
        .iter()
        .map(|r| zone(r, "DomainId", "Name", "RecordCount"))
        .collect()
    }
    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let domain_id = numeric_id(&z.id)?;
        let entries = pages(
            "/RecordList",
            "/RecordCountInfo/TotalCount",
            "RecordId",
            |_, offset| async move {
                Self::call(
                    c,
                    "DescribeRecordList",
                    json!({"Domain":z.name,"DomainId":domain_id,"Offset":offset,"Limit":PAGE_SIZE}),
                )
                .await
            },
        )
        .await?;
        let records = entries
            .iter()
            .map(pod_record)
            .collect::<DnsResult<Vec<_>>>()?;
        let mut lines = vec![Line::new("0", "默认")];
        let domain = json!({"Domain":z.name,"DomainId":domain_id});
        if let Ok(result) = Self::call(c, "DescribeRecordLineCategoryList", domain.clone()).await {
            dns_lines(&result["LineList"], &mut lines);
        }
        for item in &entries {
            if let Ok(name) = required(&item["Line"]) {
                lines.push(Line::new(text(&item["LineId"]), name));
            }
        }
        let min_ttl = Self::call(c, "DescribeDomainPurview", domain)
            .await
            .ok()
            .and_then(|v| {
                v["PurviewList"].as_array()?.iter().find_map(|p| {
                    if matches!(p["Name"].as_str(), Some("记录 TTL 最低" | "Min TTL value")) {
                        number(&p["Value"])
                    } else {
                        None
                    }
                })
            });
        Ok(listing(records, lines, min_ttl))
    }
    async fn apply(
        &self,
        c: &Client,
        z: &Zone,
        current: &Listing,
        change: Change<'_>,
    ) -> DnsResult<()> {
        let mut params = json!({"Domain":z.name,"DomainId":numeric_id(&z.id)?});
        let (action, r, remove_weight) = match change {
            Change::Delete(r) => {
                params["RecordId"] = json!(numeric_id(&r.id)?);
                Self::call(c, "DeleteRecord", params).await?;
                return Ok(());
            }
            Change::Update { before, after } => {
                params["RecordId"] = json!(numeric_id(&before.id)?);
                if before.enabled != after.enabled {
                    params["Status"] = json!(if after.enabled { "ENABLE" } else { "DISABLE" });
                    let response = Self::call(c, "ModifyRecordStatus", params).await?;
                    required(&response["RecordId"])?;
                    return Ok(());
                }
                (
                    "ModifyRecord",
                    after,
                    before.weight.is_some() && after.weight.is_none(),
                )
            }
            Change::Create(r) => ("CreateRecord", r, false),
        };
        if r.ttl > 604800 || r.weight.is_some_and(|v| v > 100) {
            return Err(DnsError::Invalid(
                "DNSPod 的 TTL 不得超过 604800 秒，权重不得超过 100",
            ));
        }
        let line = current
            .lines
            .iter()
            .find(|l| l.id == r.line)
            .ok_or(DnsError::Invalid("请选择可用的 DNSPod 线路"))?;
        params["RecordType"] = json!(r.kind);
        params["SubDomain"] = json!(r.name);
        params["Value"] = json!(r.value);
        params["RecordLine"] = json!(line.name);
        params["RecordLineId"] = json!(line.id);
        params["TTL"] = json!(r.ttl);
        params["Remark"] = json!(r.remark);
        params["Status"] = json!(if r.enabled { "ENABLE" } else { "DISABLE" });
        if let Some(mx) = r.priority {
            params["MX"] = json!(mx);
        }
        if remove_weight || r.weight.is_some() {
            params["Weight"] = json!(r.weight.unwrap_or(0));
        }
        let reply = Self::call(c, action, params).await?;
        required(&reply["RecordId"])?;
        Ok(())
    }
}

fn supports_routing(kind: &str) -> bool {
    matches!(kind, "A" | "AAAA" | "CNAME")
}

fn edge_record(z: &Zone, row: &Value) -> DnsResult<Record> {
    let name = z.relative(&required(&row["Name"])?);
    let kind = required(&row["Type"])?;
    let routing = supports_routing(&kind);
    Ok(Record {
        id: required(&row["RecordId"])?,
        priority: mx(&kind, &row["Priority"])?,
        readonly: !COMMON.contains(&kind.as_str()) || kind == "NS" && name == "@",
        name,
        kind,
        ttl: number(&row["TTL"]).ok_or(BAD_REPLY)?,
        value: required(&row["Content"])?,
        line: row["Location"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("Default")
            .into(),
        enabled: status(&row["Status"])?,
        weight: number(&row["Weight"]).filter(|_| routing),
        ..Default::default()
    })
}

#[async_trait]
impl Provider for EdgeOne {
    fn spec(&self) -> Spec {
        let mut fields = fields();
        fields.push(Field::select(
            "site_type",
            "API 接入点",
            &[("cn", "中国站"), ("intl", "国际站")],
        ));
        Spec {
            types: COMMON,
            status: true,
            weight: true,
            note: "仅列出 NS 接入的站点。支持现有线路。A、AAAA 和 CNAME 记录权重为 0 时不解析。",
            ..Spec::new("tencenteo", "腾讯云 EdgeOne", fields)
        }
    }
    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        pages("/Zones", "/TotalCount", "ZoneId", |_, offset| async move {
            Self::call(c,"DescribeZones",json!({
                "Offset":offset,"Limit":PAGE_SIZE,"Filters":[{"Name":"zone-type","Values":["full"]}]
            })).await
        })
        .await?
        .iter()
        .map(|row| zone(row, "ZoneId", "ZoneName", "RecordCount"))
        .collect()
    }
    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let records = pages(
            "/DnsRecords",
            "/TotalCount",
            "RecordId",
            |_, offset| async move {
                Self::call(
                    c,
                    "DescribeDnsRecords",
                    json!({"Offset":offset,"Limit":PAGE_SIZE,"ZoneId":z.id}),
                )
                .await
            },
        )
        .await?
        .iter()
        .map(|row| edge_record(z, row))
        .collect::<DnsResult<Vec<_>>>()?;
        Ok(listing(records, vec![Line::new("Default", "默认")], None))
    }
    async fn apply(&self, c: &Client, z: &Zone, _: &Listing, change: Change<'_>) -> DnsResult<()> {
        let r = match change {
            Change::Delete(r) => {
                Self::call(
                    c,
                    "DeleteDnsRecords",
                    json!({"ZoneId":z.id,"RecordIds":[r.id]}),
                )
                .await?;
                return Ok(());
            }
            Change::Update { before, after } if before.enabled != after.enabled => {
                let key = if after.enabled {
                    "RecordsToEnable"
                } else {
                    "RecordsToDisable"
                };
                Self::call(
                    c,
                    "ModifyDnsRecordsStatus",
                    json!({"ZoneId":z.id,(key):[before.id]}),
                )
                .await?;
                return Ok(());
            }
            Change::Create(r) | Change::Update { after: r, .. } => r,
        };
        if r.ttl > 86400 || r.priority.is_some_and(|p| p > 50) {
            return Err(DnsError::Invalid(
                "EdgeOne 的 TTL 最大为 86400 秒，MX 优先级最大为 50",
            ));
        }
        let mut entry = json!({"Name":z.fqdn(&r.name),"Type":r.kind,"Content":r.value,"TTL":r.ttl});
        if let Some(p) = r.priority {
            entry["Priority"] = json!(p);
        }
        if supports_routing(&r.kind) {
            if r.weight.is_some_and(|w| w > 100) {
                return Err(DnsError::Invalid("EdgeOne 权重应在 0 至 100 之间"));
            }
            entry["Location"] = json!(r.line);
            entry["Weight"] = json!(r.weight.map(i64::from).unwrap_or(-1));
        } else if r.weight.is_some() || r.line != "Default" {
            return Err(DnsError::Invalid(
                "EdgeOne 仅 A、AAAA 和 CNAME 记录支持线路和权重",
            ));
        }
        if let Change::Update { before, .. } = change {
            // The current 2022-09-01 API uses a collection even for one record.
            entry["RecordId"] = json!(before.id);
            Self::call(
                c,
                "ModifyDnsRecords",
                json!({"ZoneId":z.id,"DnsRecords":[entry]}),
            )
            .await?;
        } else {
            entry["ZoneId"] = json!(z.id);
            let reply = Self::call(c, "CreateDnsRecord", entry).await?;
            required(&reply["RecordId"])?;
        }
        Ok(())
    }
}
