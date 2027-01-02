use super::*;
use std::collections::BTreeMap;

pub(super) struct GoEdge;

struct Session<'a> {
    client: &'a Client,
    token: &'a str,
}

impl<'a> Session<'a> {
    async fn open(c: &'a Client) -> DnsResult<Self> {
        let token = c.session.get_or_try_init(|| Self::login(c)).await?;
        Ok(Self { client: c, token })
    }

    async fn login(c: &Client) -> DnsResult<String> {
        let endpoint = c.get("endpoint").trim_end_matches('/');
        let url = format!("{endpoint}/APIAccessTokenService/getAPIAccessToken");
        let req = c.request("POST", &url).await?.json(&json!({
            "type": c.get("user_type"),
            "accessKeyId": c.get("access_key_id"),
            "accessKey": c.get("access_key"),
        }));
        let res = json_response(req).await?;
        check_code(&res["code"], 200).map_err(|_| DnsError::Auth)?;
        let token = res["data"]["token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(BAD_REPLY)?;
        Ok(token.into())
    }

    async fn call(&self, path: &str, params: Value) -> DnsResult<Value> {
        let endpoint = self.client.get("endpoint").trim_end_matches('/');
        let req = self
            .client
            .request("POST", &format!("{endpoint}/{path}"))
            .await?
            .header("X-Edge-Access-Token", self.token)
            .json(&params);
        let mut data = json_response(req).await?;
        check_code(&data["code"], 200)?;
        Ok(data["data"].take())
    }
}

fn route(routes: &mut BTreeMap<String, String>, row: &Value) -> DnsResult<String> {
    let code = required(&row["code"])?;
    if code.contains(',') {
        return Err(BAD_REPLY);
    }
    let label = row["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(&code);
    routes.insert(code.clone(), label.into());
    Ok(code)
}

fn record(row: &Value, routes: &mut BTreeMap<String, String>) -> DnsResult<Record> {
    let mut codes = Vec::new();
    if !row["nsRoutes"].is_null() {
        for item in array(&row["nsRoutes"])? {
            codes.push(route(routes, item)?);
        }
    }
    if codes.is_empty() && !row["nsRouteCodes"].is_null() {
        for value in array(&row["nsRouteCodes"])? {
            let code = required(value)?;
            if code.contains(',') {
                return Err(BAD_REPLY);
            }
            codes.push(code)
        }
    }
    if codes.is_empty() {
        codes.push("default".into())
    }
    let line = codes.join(",");
    let label = codes
        .iter()
        .map(|id| routes.get(id).unwrap_or(id).as_str())
        .collect::<Vec<_>>()
        .join("、");
    routes.entry(line.clone()).or_insert(label);
    let kind = required(&row["type"])?.to_ascii_uppercase();
    Ok(Record {
        id: required(&row["id"])?,
        name: relative(&row["name"])?,
        line,
        priority: if kind == "MX" && row["mxPriority"].is_null() {
            Some(0)
        } else {
            priority(&kind, &row["mxPriority"])?
        },
        weight: number(&row["weight"]).filter(|n| *n != 0),
        enabled: if row["isOn"].is_null() {
            false
        } else {
            flag(&row["isOn"])?
        },
        ttl: number(&row["ttl"]).ok_or(BAD_REPLY)?,
        remark: text(&row["description"]),
        readonly: !TYPES.contains(&kind.as_str()),
        kind,
        value: required(&row["value"])?,
        ..Default::default()
    })
}

fn payload(z: &Zone, r: &Record) -> DnsResult<Value> {
    let routes = if r.line.is_empty() {
        vec!["default"]
    } else {
        r.line.split(',').collect()
    };
    Ok(json!({
        "nsDomainId": numeric_id(&z.id)?,
        "name": r.name,
        "type": r.kind,
        "value": r.value,
        "ttl": r.ttl,
        "nsRouteCodes": routes,
        "weight": r.weight.unwrap_or(0),
        "mxPriority": r.priority.unwrap_or(0),
        "description": r.remark,
    }))
}

#[async_trait]
impl Provider for GoEdge {
    fn spec(&self) -> Spec {
        Spec {
            status: true,
            remark: true,
            weight: true,
            min_ttl: 1,
            types: TYPES,
            note: "填写 HTTP API 节点地址，使用管理员密钥时可以额外指定用户 ID。",
            ..Spec::new(
                "goedge",
                "GoEdge 智能 DNS",
                vec![
                    Field::text("endpoint", "API 节点地址"),
                    Field::text("access_key_id", "Access Key ID"),
                    Field::secret("access_key", "Access Key"),
                    Field::select(
                        "user_type",
                        "密钥类型",
                        &[("admin", "管理员"), ("user", "用户")],
                    ),
                    Field::text("ns_cluster_id", "DNS 集群 ID"),
                    Field::text("user_id", "用户 ID").optional(),
                ],
            )
        }
    }

    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        let cluster = numeric_id(c.get("ns_cluster_id"))
            .map_err(|_| DnsError::Invalid("DNS 集群 ID 应为正整数"))?;
        let mut query = json!({"nsClusterId":cluster});
        if c.get("user_type") == "admin" && !c.get("user_id").is_empty() {
            query["userId"] = json!(
                numeric_id(c.get("user_id"))
                    .map_err(|_| DnsError::Invalid("用户 ID 应为正整数"))?
            )
        }
        let session = Session::open(c).await?;
        let count = session
            .call("NSDomainService/countAllNSDomains", query.clone())
            .await?;
        let total = if count == json!({}) {
            0
        } else {
            number(&count["count"]).ok_or(BAD_REPLY)?
        };
        if total == 0 {
            // A wrong cluster ID can yield count=0. Confirm access before
            // treating that as an empty account and replacing a snapshot.
            let data = session
                .call(
                    "NSClusterService/findNSCluster",
                    json!({"nsClusterId": cluster}),
                )
                .await?;
            if numeric_id(&required(&data["nsCluster"]["id"])?)? != cluster {
                return Err(BAD_REPLY);
            }
            return Ok(Vec::new());
        }
        let query = &query;
        let session = &session;
        pages(
            |_, offset| async move {
                let mut p = query.clone();
                p["offset"] = json!(offset);
                p["size"] = json!(PAGE_SIZE);
                let mut data = session.call("NSDomainService/listNSDomains", p).await?;
                Ok((data["nsDomains"].take(), total))
            },
            |row| {
                Ok(Zone::new(
                    numeric_id(&required(&row["id"])?)?.to_string(),
                    required(&row["name"])?,
                ))
            },
        )
        .await
    }

    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let session = Session::open(c).await?;
        let mut records = Vec::new();
        let mut routes = BTreeMap::new();
        // listNSRecords has no total counter. A short page ends the result.
        for page in 1..=MAX_PAGES {
            let params = json!({
                "nsDomainId": numeric_id(&z.id)?,
                "size": PAGE_SIZE,
                "offset": records.len(),
            });
            let data = session
                .call("NSRecordService/listNSRecords", params)
                .await?;
            if data == json!({}) {
                break;
            }
            let rows = array(&data["nsRecords"])?;
            if records.len() + rows.len() > MAX_ITEMS {
                return Err(TOO_MANY);
            }
            for row in rows {
                records.push(record(row, &mut routes)?)
            }
            if rows.len() < PAGE_SIZE {
                break;
            }
            if page == MAX_PAGES {
                return Err(TOO_MANY);
            }
        }
        // Route discovery can be restricted for non-administrator keys. The
        // codes already returned with records must always survive an edit.
        let operations = [
            "findAllDefaultWorldRegionRoutes",
            "findAllDefaultChinaProvinceRoutes",
            "findAllDefaultISPRoutes",
            "findAllAgentNSRoutes",
            "findAllNSRoutes",
        ];
        let session = &session;
        let catalogs = futures_util::future::join_all(operations.map(|op| async move {
            session
                .call(&format!("NSRouteService/{op}"), json!({}))
                .await
        }))
        .await;
        for catalog in catalogs.into_iter().flatten() {
            if let Some(rows) = catalog["nsRoutes"].as_array() {
                for row in rows {
                    let _ = route(&mut routes, row);
                }
            }
        }
        routes.remove("default");
        let mut lines = vec![Line::new("default", "默认线路")];
        lines.extend(routes.into_iter().map(|(id, label)| Line::new(id, label)));
        Ok(Listing {
            records,
            lines,
            ..Default::default()
        })
    }

    async fn apply(&self, c: &Client, z: &Zone, _: &Listing, change: Change<'_>) -> DnsResult<()> {
        let (path, p) = match change {
            Change::Create(r) => ("NSRecordService/createNSRecord", payload(z, r)?),
            Change::Update { before, after } => {
                let mut p = payload(z, after)?;
                p["nsRecordId"] = json!(numeric_id(&before.id)?);
                p["isOn"] = json!(after.enabled);
                ("NSRecordService/updateNSRecord", p)
            }
            Change::Delete(r) => (
                "NSRecordService/deleteNSRecord",
                json!({"nsRecordId":numeric_id(&r.id)?}),
            ),
        };
        let data = Session::open(c).await?.call(path, p).await?;
        if matches!(change, Change::Create(_)) {
            numeric_id(&required(&data["nsRecordId"])?)?;
        }
        Ok(())
    }
}
