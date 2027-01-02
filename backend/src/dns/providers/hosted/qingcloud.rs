//! QingCloud RouteWize DNS. The host list is not a record list: each host
//! is expanded into its per-view sets, then groups and individual values.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

pub(super) struct QingCloud;
const TYPES: &[&str] = &["A", "AAAA", "CNAME", "MX", "TXT", "NS", "SRV", "CAA"];

fn authorization(c: &Client, method: &str, path: &str, date: &str) -> String {
    let sig = STANDARD.encode(hmac256(
        c.get("secret_access_key"),
        format!("{method}\n{date}\n{path}"),
    ));
    format!("QC-HMAC-SHA256 {}:{sig}", c.get("access_key_id"))
}

async fn request(c: &Client, path: &str, params: Value) -> DnsResult<Value> {
    let root = match c.get("endpoint").trim_end_matches('/') {
        "" => "https://api.routewize.com",
        s => s,
    };
    let method = if params.is_null() { "GET" } else { "POST" };
    let date = utc().format("%a, %d %b %Y %H:%M:%S GMT").to_string();
    let mut req = c
        .request(method, &format!("{root}{path}"))
        .await?
        .header("Authorization", authorization(c, method, path, &date))
        .header("Date", date);
    if !params.is_null() {
        req = req.json(&params);
    }
    let data = json_response(req).await?;
    // /dns/host/ omits code on success, unlike all write endpoints.
    if data["code"].is_null() {
        if path.starts_with("/v1/dns/host/?") && data["domains"].is_array() {
            return Ok(data);
        }
        return Err(BAD_REPLY);
    }
    if number(&data["code"]) != Some(0) {
        return Err(REJECTED);
    }
    Ok(data)
}

fn numeric(v: &Value) -> DnsResult<String> {
    let s = text(v);
    s.parse::<u64>().map_err(|_| BAD_REPLY)?;
    Ok(s)
}

fn in_zone(v: &Value, z: &Zone) -> DnsResult<()> {
    if !string(&v["zone_name"])?
        .trim_end_matches('.')
        .eq_ignore_ascii_case(&z.name)
    {
        return Err(BAD_REPLY);
    }
    Ok(())
}

async fn lines(c: &Client, z: &Zone) -> DnsResult<Vec<Line>> {
    let mut lines = vec![Line::new("0", "默认")];
    let path = format!("/v1/zone/view/?type=GET_FULL&zone_name={}", escape(&z.id));
    let data = match request(c, &path, Value::Null).await {
        Err(DnsError::Auth | DnsError::Rejected(_)) => return Ok(lines),
        other => other?,
    };
    for row in listing(&data["zone_views"])? {
        let id = numeric(&row["id"])?;
        if id != "0" {
            lines.push(Line::new(id, string(&row["name"])?));
        }
    }
    Ok(lines)
}

fn add_set(z: &Zone, host: &str, set: &Value, current: &mut Listing) -> DnsResult<()> {
    in_zone(set, z)?;
    if !host.eq_ignore_ascii_case(string(&set["domain_name"])?) {
        return Err(BAD_REPLY);
    }
    let name = owner(z, host)?;
    let line = numeric(&set["view_id"])?;
    let ttl = number(&set["ttl"]).ok_or(BAD_REPLY)?;
    let mode = number(&set["mode"]).ok_or(BAD_REPLY)?;
    let kind = string(&set["rd_type"])?;
    let id = numeric(&set["domain_record_id"])?;
    if current.meta.get(&id).is_some() {
        return Err(BAD_REPLY);
    }
    if !current.lines.iter().any(|l| l.id == line) {
        current.lines.push(Line::new(&line, &line));
    }
    let groups = listing(&set["record"])?;
    if groups.is_empty() {
        return Err(BAD_REPLY);
    }
    let locked = groups
        .iter()
        .any(|g| number(&g["group_status"]).is_some_and(|v| v != 1))
        || set["status"].as_str().is_some_and(|s| s != "enabled")
        || !(1..=3).contains(&mode)
        || !TYPES.contains(&kind)
        || (name == "@" && kind == "NS");
    for group in groups {
        let weight = number(&group["weight"]).ok_or(BAD_REPLY)?;
        let data = listing(&group["data"])?;
        if data.is_empty() {
            return Err(BAD_REPLY);
        }
        if current.records.len() + data.len() > MAX_ITEMS {
            return Err(TOO_MANY);
        }
        for row in data {
            let value_id = numeric(&row["record_value_id"])?;
            let status = number(&row["status"]).ok_or(BAD_REPLY)?;
            let raw = string(&row["value"])?;
            let parsed = read_rdata(kind, raw);
            let readonly = locked || parsed.is_err() || !matches!(status, 1 | 2);
            let (value, priority) = parsed.unwrap_or_else(|_| (raw.to_string(), None));
            current.records.push(Record {
                id: format!("{id}_{value_id}"),
                name: name.clone(),
                kind: kind.into(),
                line: line.clone(),
                value,
                priority,
                ttl,
                weight: (mode == 3).then_some(weight),
                enabled: status == 1,
                readonly,
                meta: json!({"id":id,"value_id":value_id}),
                ..Record::default()
            });
        }
    }
    current.meta[id] = set.clone();
    Ok(())
}

async fn host_records(c: &Client, z: &Zone, row: &Value) -> DnsResult<Value> {
    in_zone(row, z)?;
    let full = string(&row["domain_name"])?;
    owner(z, full)?;
    let path = format!(
        "/v1/dns/host_info/?domain_name={}&zone_name={}",
        escape(full),
        escape(&z.id)
    );
    let data = request(c, &path, Value::Null).await?;
    let records = listing(&data["records"])?;
    if number(&data["total_count"]).is_some_and(|n| n as usize != records.len()) {
        return Err(BAD_REPLY);
    }
    Ok(data)
}

fn encoded(r: &Record) -> DnsResult<String> {
    // Unlike master-file syntax, these targets are sent as entered.
    if r.kind == "MX" {
        return Ok(format!("{} {}", r.priority.ok_or(INVALID_VALUE)?, r.value));
    }
    if r.kind == "TXT" {
        return rdata(r);
    }
    Ok(r.value.clone())
}

fn body(z: &Zone, r: &Record, groups: &[Value], mode: u32) -> DnsResult<Value> {
    let view = r.line.parse::<u32>().map_err(|_| INVALID_VALUE)?;
    Ok(
        json!({"zone_name":z.id,"domain_name":r.name,"view_id":view,"type":r.kind,
         "ttl":r.ttl,"mode":mode,"record":serde_json::to_string(groups).map_err(|_|INVALID_VALUE)?}),
    )
}

async fn status(c: &Client, target: &str, action: &str, id: &str) -> DnsResult<()> {
    let params = json!({"target":target,"action":action,"ids":json!([id]).to_string()});
    request(c, "/v1/change_record_status/", params)
        .await
        .map(|_| ())
}

fn replace(
    set: &Value,
    value_id: &str,
    old: &Record,
    new: Option<&Record>,
) -> DnsResult<Vec<Value>> {
    let mode = number(&set["mode"]).ok_or(STALE)?;
    let mut out = Vec::new();
    let mut changed = false;
    let mut siblings = 0;
    for group in listing(&set["record"])? {
        let mut weight = number(&group["weight"]).ok_or(STALE)?;
        let mut values = Vec::new();
        let rows = listing(&group["data"])?;
        for row in rows {
            if numeric(&row["record_value_id"])? == value_id {
                if changed {
                    return Err(STALE);
                }
                changed = true;
                let Some(r) = new else { continue };
                if r.weight != old.weight {
                    if mode != 3 || rows.len() != 1 {
                        return Err(SHARED);
                    }
                    weight = r.weight.ok_or(INVALID_VALUE)?;
                }
                values.push(json!({"value":encoded(r)?,"status":row["status"]}));
            } else {
                siblings += 1;
                values.push(json!({"value":row["value"],"status":row["status"]}));
            }
        }
        if !values.is_empty() {
            out.push(json!({"values":values,"weight":weight}));
        }
    }
    if !changed {
        return Err(STALE);
    }
    if siblings > 0 && new.is_some_and(|r| !same_set(r, old) || r.ttl != old.ttl) {
        return Err(SHARED);
    }
    Ok(out)
}

#[async_trait]
impl Provider for QingCloud {
    fn spec(&self) -> Spec {
        Spec {
            types: TYPES,
            scope: "rrset",
            status: true,
            weight: true,
            note: "默认访问 https://api.routewize.com。若仅支持 HTTP，请配置可信的 HTTPS 代理地址。权重模式限 A 和 CNAME 记录。",
            ..Spec::new(
                "qingcloud",
                "青云",
                vec![
                    Field::text("access_key_id", "Access Key ID"),
                    Field::secret("secret_access_key", "Secret Access Key"),
                    Field::text("endpoint", "代理地址").optional(),
                ],
            )
        }
    }
    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        let rows = pages("zones", "/total_count", |offset| async move {
            request(
                c,
                &format!("/v1/user/zones?limit=100&offset={offset}"),
                Value::Null,
            )
            .await
        })
        .await?;
        rows.iter()
            .map(|row| {
                let name = string(&row["zone_name"])?;
                Ok(Zone::new(name, name))
            })
            .collect()
    }
    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let hosts = pages("domains", "/total_count", |offset| async move {
            request(
                c,
                &format!(
                    "/v1/dns/host/?limit=100&offset={offset}&zone_name={}",
                    escape(&z.id)
                ),
                Value::Null,
            )
            .await
        })
        .await?;
        let mut rows = Listing {
            meta: json!({}),
            lines: lines(c, z).await?,
            ..Listing::default()
        };
        // RouteWize exposes one detail call per host. Bound fan-out and never
        // replace a snapshot if even one host failed to load.
        for group in hosts.chunks(4) {
            let responses =
                futures_util::future::try_join_all(group.iter().map(|row| host_records(c, z, row)))
                    .await?;
            for (host, response) in group.iter().zip(responses) {
                for set in listing(&response["records"])? {
                    add_set(z, string(&host["domain_name"])?, set, &mut rows)?;
                }
            }
        }
        Ok(rows)
    }
    async fn apply(
        &self,
        c: &Client,
        z: &Zone,
        current: &Listing,
        change: Change<'_>,
    ) -> DnsResult<()> {
        let (old, new) = parts(change);
        if let Some(r) = new {
            if r.weight.is_some() && !matches!(r.kind.as_str(), "A" | "CNAME") {
                return Err(INVALID_VALUE);
            }
            for other in current
                .records
                .iter()
                .filter(|v| same_set(v, r) && old.is_none_or(|o| v.id != o.id))
            {
                if same_data(r, other) {
                    return Err(DUPLICATE);
                }
                if r.ttl != other.ttl {
                    return Err(SHARED);
                }
            }
        }
        let Some(old) = old else {
            let r = new.unwrap();
            let mode = if r.weight.is_some() { 3 } else { 1 };
            let groups = [
                json!({"values":[{"value":encoded(r)?,"status":1}],"weight":r.weight.unwrap_or(0)}),
            ];
            let mut data = body(z, r, &groups, mode)?;
            data["auto_merge"] = json!(2);
            let res = request(c, "/v1/record/", data).await?;
            numeric(&res["domain_record_id"])?;
            return Ok(());
        };
        if old.readonly {
            return Err(UNSUPPORTED);
        }
        let id = numeric(&old.meta["id"])?;
        let value_id = numeric(&old.meta["value_id"])?;
        let set = &current.meta[&id];
        in_zone(set, z)?;
        if !current.records.contains(old) {
            return Err(STALE);
        }
        if let Some(r) = new
            && old.enabled != r.enabled
        {
            return status(
                c,
                "value",
                if r.enabled { "enable" } else { "stop" },
                &value_id,
            )
            .await;
        }
        let groups = replace(set, &value_id, old, new)?;
        if groups.is_empty() {
            return status(c, "record", "delete", &id).await;
        }
        let params = body(
            z,
            new.unwrap_or(old),
            &groups,
            number(&set["mode"]).ok_or(STALE)?,
        )?;
        request(c, &format!("/v1/dr_id/{id}"), params)
            .await
            .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dns::transport::test::fixture;
    fn keys() -> Credentials {
        [
            ("access_key_id".into(), "example".into()),
            ("secret_access_key".into(), "secret".into()),
        ]
        .into()
    }
    #[test]
    fn signs_exact_sorted_path_and_gmt_date() {
        let header = authorization(
            &Client::new(keys(), false),
            "GET",
            "/v1/user/zones?limit=100&offset=0",
            "Tue, 02 Jan 2024 03:04:05 GMT",
        );
        assert_eq!(
            header,
            "QC-HMAC-SHA256 example:NLAA4Le5v2xeZnoARAjiE7U9l2Nt901VsIU/54uy4mM="
        );
    }
    #[tokio::test]
    async fn expands_host_details_and_preserves_group_weights_and_disabled_values() {
        let data = json!({"code":0,"records":[{"zone_name":"example.com.","domain_name":"www.example.com.","domain_record_id":9,
        "rd_type":"A","view_id":0,"ttl":120,"mode":3,"record":[
            {"weight":4,"data":[{"record_value_id":21,"value":"192.0.2.1","status":1}]},
            {"weight":6,"data":[{"record_value_id":22,"value":"192.0.2.2","status":2}]}
        ]}]});
        let (c,service)=fixture(keys(),[
            json!({"code":0,"zones":[{"zone_name":"example.com."}],"total_count":1}),
            json!({"domains":[{"zone_name":"example.com.","domain_name":"www.example.com."}],"total_count":1}),
            json!({"code":0,"zone_views":[{"id":0,"name":"*"}]}),data,
            json!({"code":0}),json!({"code":0})].into_iter().map(|v|(200,v.to_string())).collect()).await;
        let z = &QingCloud.zones(&c).await.unwrap()[0];
        let current = QingCloud.records(&c, z).await.unwrap();
        let before = &current.records[0];
        let after = Record {
            value: "192.0.2.3".into(),
            weight: Some(2),
            ..before.clone()
        };
        QingCloud
            .apply(
                &c,
                z,
                &current,
                Change::Update {
                    before,
                    after: &after,
                },
            )
            .await
            .unwrap();
        let paused = Record {
            enabled: false,
            ..before.clone()
        };
        QingCloud
            .apply(
                &c,
                z,
                &current,
                Change::Update {
                    before,
                    after: &paused,
                },
            )
            .await
            .unwrap();
        let req = service.requests.lock().unwrap();
        assert_eq!(
            req[3].uri,
            "/v1/dns/host_info/?domain_name=www.example.com.&zone_name=example.com."
        );
        assert_eq!(req[4].uri, "/v1/dr_id/9");
        let body: Value = serde_json::from_str(&req[4].body).unwrap();
        let groups: Value = serde_json::from_str(body["record"].as_str().unwrap()).unwrap();
        assert_eq!(
            groups[0],
            json!({"weight":2,"values":[{"value":"192.0.2.3","status":1}]})
        );
        assert_eq!(
            groups[1],
            json!({"weight":6,"values":[{"value":"192.0.2.2","status":2}]})
        );
        assert_eq!(
            serde_json::from_str::<Value>(&req[5].body).unwrap(),
            json!({"target":"value","action":"stop","ids":"[\"21\"]"})
        );
    }
}
