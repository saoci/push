//! Both Alibaba services expose RPC APIs, but their record formats and
//! supported methods differ. All user data is encoded before ACS3 signing.
use super::*;

pub(super) struct Aliyun;
pub(super) struct Esa;

async fn call(
    c: &Client,
    host: &'static str,
    version: &str,
    method: &'static str,
    action: &str,
    query: Value,
) -> DnsResult<Value> {
    let mut req = Request::new(method, host, "/", &query);
    req.header("x-acs-action", action);
    req.header("x-acs-version", version);
    req.header("x-acs-date", utc().format("%Y-%m-%dT%H:%M:%SZ"));
    req.header("x-acs-signature-nonce", uuid::Uuid::new_v4().simple());
    req.header("x-acs-content-sha256", req.body_hash());
    let auth = req.acs3(c);
    let reply = json_response(req.build(c, auth).await?).await?;
    if !reply["Code"].is_null() {
        return Err(api_error(&reply["Code"]));
    }
    required(&reply["RequestId"])?;
    Ok(reply)
}

async fn dns(c: &Client, action: &str, query: Value) -> DnsResult<Value> {
    let reply = call(
        c,
        "alidns.aliyuncs.com",
        "2015-01-09",
        "POST",
        action,
        query,
    )
    .await?;
    if matches!(
        action,
        "UpdateDomainRecord"
            | "DeleteDomainRecord"
            | "UpdateDNSSLBWeight"
            | "SetDomainRecordStatus"
    ) {
        required(&reply["RecordId"])?;
    }
    Ok(reply)
}

fn dns_record(row: &Value) -> DnsResult<Record> {
    let kind = required(&row["Type"])?;
    let name = required(&row["RR"])?.to_ascii_lowercase();
    Ok(Record {
        id: required(&row["RecordId"])?,
        priority: mx(&kind, &row["Priority"])?,
        readonly: row["Locked"] == true
            || !COMMON.contains(&kind.as_str())
            || kind == "NS" && name == "@",
        name,
        kind,
        value: required(&row["Value"])?,
        ttl: number(&row["TTL"]).ok_or(BAD_REPLY)?,
        line: required(&row["Line"])?,
        weight: number(&row["Weight"]).filter(|w| *w > 0 && row["LbaStatus"] != false),
        enabled: status(&row["Status"])?,
        remark: text(&row["Remark"]),
        ..Default::default()
    })
}

#[async_trait]
impl Provider for Aliyun {
    fn spec(&self) -> Spec {
        Spec {
            types: COMMON,
            note: "权重仅可调整已开启负载均衡的记录。更改备注或权重需要对应的额外权限。",
            min_ttl: 1,
            status: true,
            weight: true,
            remark: true,
            ..Spec::new("aliyun", "阿里云 DNS", access_keys("AccessKey Secret"))
        }
    }
    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        pages(
            "/Domains/Domain",
            "/TotalCount",
            "DomainId",
            |page, _| async move {
                dns(
                    c,
                    "DescribeDomains",
                    json!({"PageNumber":page,"PageSize":PAGE_SIZE}),
                )
                .await
            },
        )
        .await?
        .iter()
        .map(|r| zone(r, "DomainId", "DomainName", "RecordCount"))
        .collect()
    }
    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let records = pages(
            "/DomainRecords/Record",
            "/TotalCount",
            "RecordId",
            |page, _| async move {
                dns(
                    c,
                    "DescribeDomainRecords",
                    json!({"DomainName":z.name,"PageNumber":page,"PageSize":PAGE_SIZE}),
                )
                .await
            },
        )
        .await?
        .iter()
        .map(dns_record)
        .collect::<DnsResult<Vec<_>>>()?;
        let mut lines = vec![Line::new("default", "默认")];
        let mut min_ttl = None;
        if let Ok(info) = dns(
            c,
            "DescribeDomainInfo",
            json!({"DomainName":z.name,"NeedDetailAttributes":true,"Lang":"zh"}),
        )
        .await
        {
            min_ttl = number(&info["MinTtl"]);
            if let Some(list) = info["RecordLines"]["RecordLine"].as_array() {
                for item in list {
                    lines.push(Line::new(
                        text(&item["LineCode"]),
                        text(&item["LineDisplayName"]),
                    ));
                }
            }
        }
        Ok(listing(records, lines, min_ttl))
    }
    async fn apply(&self, c: &Client, z: &Zone, _: &Listing, change: Change<'_>) -> DnsResult<()> {
        let (previous, target) = match change {
            Change::Delete(r) => {
                dns(c, "DeleteDomainRecord", json!({"RecordId":r.id})).await?;
                return Ok(());
            }
            Change::Update { before, after } if before.enabled != after.enabled => {
                let state = if after.enabled { "Enable" } else { "Disable" };
                dns(
                    c,
                    "SetDomainRecordStatus",
                    json!({"RecordId":before.id,"Status":state}),
                )
                .await?;
                return Ok(());
            }
            Change::Update { before, after } => (Some(before), after),
            Change::Create(r) => (None, r),
        };
        let update_weight = previous.and_then(|r| r.weight) != target.weight;
        if update_weight
            && (previous.and_then(|r| r.weight).is_none()
                || !matches!(target.weight, Some(1..=100)))
        {
            return Err(DnsError::Invalid(
                "阿里云仅支持为已开启负载均衡的记录调整 1 至 100 的权重",
            ));
        }
        if target.kind == "MX" && !matches!(target.priority, Some(1..=50)) {
            return Err(DnsError::Invalid("阿里云 MX 优先级应在 1 至 50 之间"));
        }
        let update_remark = previous.map(|r| r.remark.as_str()).unwrap_or("") != target.remark;
        let payload = |r: &Record| json!({"RR":r.name, "Type":r.kind, "Value":r.value, "Line":r.line, "TTL":r.ttl, "Priority":r.priority});
        let mut params = payload(target);
        let mut changed = false;
        let id = if let Some(old) = previous {
            if payload(old) != params {
                params["RecordId"] = json!(old.id);
                dns(c, "UpdateDomainRecord", params).await?;
                changed = true;
            }
            old.id.clone()
        } else {
            params["DomainName"] = json!(z.name);
            let res = dns(c, "AddDomainRecord", params).await?;
            changed = true;
            required(&res["RecordId"])?
        };
        // These two APIs are independent writes. A later failure can't undo
        // an earlier success. Do not classify it as safe to replay.
        let partial = |err| {
            if changed {
                DnsError::Unknown("部分修改已提交，请刷新核对解析记录、权重和备注")
            } else {
                err
            }
        };
        if update_weight {
            dns(
                c,
                "UpdateDNSSLBWeight",
                json!({"RecordId":id,"Weight":target.weight}),
            )
            .await
            .map_err(partial)?;
        }
        if update_remark {
            dns(
                c,
                "UpdateDomainRecordRemark",
                json!({"RecordId":id,"Remark":target.remark}),
            )
            .await
            .map_err(|err| {
                if update_weight {
                    DnsError::Unknown("权重已修改，请核对备注")
                } else {
                    partial(err)
                }
            })?;
        }
        Ok(())
    }
}

async fn esa(c: &Client, action: &str, query: Value) -> DnsResult<Value> {
    let host = match c.get("region") {
        "ap-southeast-1" => "esa.ap-southeast-1.aliyuncs.com",
        "cn-hangzhou" | "" => "esa.cn-hangzhou.aliyuncs.com",
        _ => return Err(DnsError::Invalid("ESA 接入点无效")),
    };
    let method = if matches!(action, "ListSites" | "ListRecords") {
        "GET"
    } else {
        "POST"
    };
    call(c, host, "2024-09-10", method, action, query).await
}

fn esa_record(z: &Zone, row: &Value) -> DnsResult<Record> {
    let name = z.relative(&required(&row["RecordName"])?);
    let data = &row["Data"];
    let mut value = text(&data["Value"]);
    let mut kind = required(&row["RecordType"])?;
    match kind.as_str() {
        "A/AAAA" => {
            // A multi-address ESA configuration stays read-only.
            if let Ok(addr) = value.parse::<std::net::IpAddr>() {
                kind = if addr.is_ipv4() { "A" } else { "AAAA" }.to_string();
            }
        }
        "SRV" => {
            value = format!(
                "{} {} {} {value}",
                required(&data["Priority"])?,
                required(&data["Weight"])?,
                required(&data["Port"])?
            )
        }
        "CAA" => {
            value = format!(
                "{} {} \"{}\"",
                required(&data["Flag"])?,
                required(&data["Tag"])?,
                value.trim_matches('"')
            )
        }
        _ => {}
    }
    let ttl = number(&row["Ttl"]).ok_or(BAD_REPLY)?;
    let readonly = !COMMON.contains(&kind.as_str())
        || kind == "NS" && name == "@"
        || kind == "CNAME" && !matches!(text(&row["RecordSourceType"]).as_str(), "" | "Domain")
        || !text(&row["AuthConf"]["AuthType"]).is_empty()
        || !text(&data["TunnelRouteId"]).is_empty()
        || number(&data["VpcTunnelId"]).is_some_and(|id| id > 0)
        || value.is_empty();
    if value.is_empty() {
        value = "服务商托管".into();
    }
    Ok(Record {
        id: required(&row["RecordId"])?,
        priority: mx(&kind, &data["Priority"])?,
        name,
        kind,
        value,
        readonly,
        ttl: if ttl == 1 { 0 } else { ttl },
        proxied: row["Proxied"].as_bool().unwrap_or(false),
        remark: text(&row["Comment"]),
        // Only retain settings required to round-trip a normal origin.
        // AuthConf may contain origin credentials, so never keep the raw row.
        meta: json!({
            "BizName":row["BizName"], "HostPolicy":row["HostPolicy"],
            "HttpPorts":row["HttpPorts"], "HttpsPorts":row["HttpsPorts"]
        }),
        ..Default::default()
    })
}

fn esa_data(r: &Record) -> DnsResult<Value> {
    Ok(match r.kind.as_str() {
        "MX" => json!({"Value":r.value,"Priority":r.priority}),
        "SRV" => {
            let (priority, weight, port, target) = srv(&r.value)?;
            json!({"Value":target,"Priority":priority,"Weight":weight,"Port":port})
        }
        "CAA" => {
            let mut fields = r.value.splitn(3, ' ');
            let invalid = DnsError::Invalid("CAA 记录格式应为标志、标签和带引号的值");
            let flags = fields
                .next()
                .and_then(|s| s.parse::<u8>().ok())
                .ok_or(invalid)?;
            let tag = fields.next().filter(|s| !s.is_empty()).ok_or(invalid)?;
            let value = fields
                .next()
                .and_then(|s| s.strip_prefix('"')?.strip_suffix('"'))
                .ok_or(invalid)?;
            json!({"Flag":flags,"Tag":tag,"Value":value})
        }
        _ => json!({"Value":r.value}),
    })
}

#[async_trait]
impl Provider for Esa {
    fn spec(&self) -> Spec {
        let mut fields = access_keys("AccessKey Secret");
        fields.push(Field::select(
            "region",
            "API 接入点",
            &[("cn-hangzhou", "中国内地"), ("ap-southeast-1", "新加坡")],
        ));
        Spec {
            types: COMMON,
            min_ttl: 30,
            auto_ttl: true,
            remark: true,
            proxy: true,
            note: "仅支持 NS 接入。主机记录名称无法原地修改。多地址及特殊源站记录仅供查看。",
            ..Spec::new("aliyunesa", "阿里云 ESA", fields)
        }
    }
    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        pages("/Sites", "/TotalCount", "SiteId", |page, _| async move {
            esa(
                c,
                "ListSites",
                json!({"AccessType":"NS","PageNumber":page,"PageSize":PAGE_SIZE}),
            )
            .await
        })
        .await?
        .iter()
        .map(|r| zone(r, "SiteId", "SiteName", "RecordCount"))
        .collect()
    }
    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let records = pages(
            "/Records",
            "/TotalCount",
            "RecordId",
            |page, _| async move {
                esa(
                    c,
                    "ListRecords",
                    json!({"SiteId":z.id,"PageNumber":page,"PageSize":PAGE_SIZE}),
                )
                .await
            },
        )
        .await?
        .iter()
        .map(|row| esa_record(z, row))
        .collect::<DnsResult<Vec<_>>>()?;
        Ok(Listing {
            records,
            ..Default::default()
        })
    }
    async fn apply(&self, c: &Client, z: &Zone, _: &Listing, change: Change<'_>) -> DnsResult<()> {
        let (action, mut params, r, origin) = match change {
            Change::Delete(r) => {
                esa(c, "DeleteRecord", json!({"RecordId":r.id})).await?;
                return Ok(());
            }
            Change::Create(r) => (
                "CreateRecord",
                json!({"SiteId":z.id,"RecordName":z.fqdn(&r.name)}),
                r,
                &Value::Null,
            ),
            Change::Update { before, after } => {
                if before.name != after.name {
                    return Err(DnsError::Invalid("ESA 不支持直接修改主机记录名称"));
                }
                (
                    "UpdateRecord",
                    json!({"RecordId":before.id}),
                    after,
                    &before.meta,
                )
            }
        };
        if r.ttl > 86400 {
            return Err(DnsError::Invalid("ESA 的 TTL 不能超过 86400 秒"));
        }
        params["Ttl"] = json!(r.ttl.max(1));
        params["Type"] = json!(match r.kind.as_str() {
            "A" | "AAAA" => "A/AAAA",
            other => other,
        });
        params["Data"] = json!(esa_data(r)?.to_string());
        params["Comment"] = json!(r.remark);
        params["Proxied"] = json!(r.proxied);
        if r.proxied {
            if !matches!(r.kind.as_str(), "A" | "AAAA" | "CNAME") {
                return Err(DnsError::Invalid("ESA 仅支持代理 A、AAAA 和 CNAME 记录"));
            }
            let biz = origin["BizName"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("web");
            params["BizName"] = json!(biz);
            for key in ["HttpPorts", "HttpsPorts"] {
                if let Some(ports) = origin[key].as_str().filter(|s| !s.is_empty()) {
                    params[key] = json!(ports);
                }
            }
        }
        if r.kind == "CNAME" {
            params["SourceType"] = json!("Domain");
            if let Some(policy) = origin["HostPolicy"].as_str().filter(|s| !s.is_empty()) {
                params["HostPolicy"] = json!(policy);
            }
        }
        let reply = esa(c, action, params).await?;
        if action == "CreateRecord" {
            required(&reply["RecordId"])?;
        }
        Ok(())
    }
}
