//! Huawei Cloud DNS v2.1. A record set has one ID, line and weight but
//! multiple record values. Each row carries the set ID and its original data.
use super::*;

pub(super) struct Huawei;
const HOST: &str = "dns.myhuaweicloud.com";
const TYPES: &[&str] = &["A", "AAAA", "CNAME", "MX", "TXT", "NS", "SRV", "CAA"];
const DEFAULT: &str = "default_view";

fn sign(c: &Client, method: &str, path: &str, query: &str, body: &str, date: &str) -> String {
    let (content, field) = if body.is_empty() {
        ("", "")
    } else {
        ("content-type:application/json\n", "content-type;")
    };
    let headers = format!("{content}host:{HOST}\nx-sdk-date:{date}\n");
    let signed = format!("{field}host;x-sdk-date");
    let canonical = format!(
        "{method}\n{path}/\n{query}\n{headers}\n{signed}\n{}",
        sha256(body)
    );
    let message = format!("SDK-HMAC-SHA256\n{date}\n{}", sha256(canonical));
    let sig = hex::encode(hmac256(c.get("secret_access_key"), message));
    format!(
        "SDK-HMAC-SHA256 Access={}, SignedHeaders={signed}, Signature={sig}",
        c.get("access_key_id")
    )
}

async fn request(
    c: &Client,
    method: &str,
    path: &str,
    query: &str,
    params: Option<Value>,
) -> DnsResult<Value> {
    let body = params.map(|v| v.to_string()).unwrap_or_default();
    let date = utc().format("%Y%m%dT%H%M%SZ").to_string();
    let mut url = format!("https://{HOST}{path}");
    if !query.is_empty() {
        url.push('?');
        url.push_str(query);
    }
    let mut req = c
        .request(method, &url)
        .await?
        .header("X-Sdk-Date", &date)
        .header("Authorization", sign(c, method, path, query, &body, &date));
    if !body.is_empty() {
        req = req.header("Content-Type", "application/json").body(body);
    }
    let data = json_response(req).await?;
    if !data["error_code"].is_null() || !data["error"].is_null() {
        return Err(REJECTED);
    }
    Ok(data)
}

async fn list(c: &Client, path: &str, key: &str) -> DnsResult<Vec<Value>> {
    pages(key, "/metadata/total_count", |offset| async move {
        request(c, "GET", path, &format!("limit=500&offset={offset}"), None).await
    })
    .await
}

async fn lines(c: &Client, root: &str) -> DnsResult<Vec<Line>> {
    let mut lines = vec![
        Line::new(DEFAULT, "全网默认"),
        Line::new("Dianxin", "电信"),
        Line::new("Liantong", "联通"),
        Line::new("Yidong", "移动"),
        Line::new("Jiaoyuwang", "教育网"),
        Line::new("Tietong", "铁通"),
        Line::new("Pengboshi", "鹏博士"),
        Line::new("Abroad", "境外"),
    ];
    let rows = match list(c, &format!("{root}/lines"), "lines").await {
        // The optional custom-lines permission is independent of listing RRs.
        Err(DnsError::Auth | DnsError::Rejected(_)) => return Ok(lines),
        rows => rows?,
    };
    for row in rows {
        let id = string(&row["line"])?;
        if !lines.iter().any(|l| l.id == id) {
            lines.push(Line::new(id, row["line_name"].as_str().unwrap_or(id)));
        }
    }
    Ok(lines)
}

fn add_set(z: &Zone, set: Value, current: &mut Listing) -> DnsResult<()> {
    let id = path_id(string(&set["id"])?)?;
    if set["zone_id"].as_str().is_some_and(|v| v != z.id) {
        return Err(BAD_REPLY);
    }
    let name = owner(z, string(&set["name"])?)?;
    let kind = string(&set["type"])?;
    let line = set["line"].as_str().unwrap_or(DEFAULT);
    let status = string(&set["status"])?;
    let ttl = number(&set["ttl"]).ok_or(BAD_REPLY)?;
    let weight = number(&set["weight"]);
    let remark = text(&set["description"]);
    if !current.lines.iter().any(|l| l.id == line) {
        current.lines.push(Line::new(line, line));
    }
    if let Some(alias) = set["alias_target"]["resource_domain_name"].as_str() {
        current.records.push(Record {
            id: id.into(),
            name,
            kind: kind.into(),
            value: alias.into(),
            ttl,
            line: line.into(),
            readonly: true,
            remark,
            ..Record::default()
        });
        return Ok(());
    }
    let rows = listing(&set["records"])?;
    if rows.is_empty() {
        return Err(BAD_REPLY);
    }
    if current.records.len() + rows.len() > MAX_ITEMS {
        return Err(TOO_MANY);
    }
    for row in rows {
        let raw = string(row)?;
        let parsed = read_rdata(kind, raw);
        let readonly = !TYPES.contains(&kind)
            || parsed.is_err()
            || !matches!(status, "ACTIVE" | "DISABLE")
            || !set["alias_target"].is_null()
            || (kind == "NS" && name == "@");
        let (value, priority) = parsed.unwrap_or_else(|_| (raw.to_owned(), None));
        let mut r = Record {
            name: name.clone(),
            kind: kind.into(),
            line: line.into(),
            ttl,
            weight,
            remark: remark.clone(),
            value,
            priority,
            enabled: status != "DISABLE",
            readonly,
            meta: json!({"id":id,"raw":raw}),
            ..Record::default()
        };
        r.id = format!("{id}:{}", r.stable_id());
        current.records.push(r);
    }
    Ok(())
}

fn payload(z: &Zone, r: &Record, values: Vec<String>) -> DnsResult<Value> {
    if r.weight.is_some_and(|v| v > 1000) {
        return Err(DnsError::Invalid("华为云权重范围为 0 到 1000"));
    }
    let mut body = json!({"name":format!("{}.",z.fqdn(&r.name)),"type":r.kind,"ttl":r.ttl,
        "line":r.line,"records":values,"description":r.remark});
    if let Some(weight) = r.weight {
        body["weight"] = json!(weight);
    }
    Ok(body)
}

#[async_trait]
impl Provider for Huawei {
    fn spec(&self) -> Spec {
        Spec {
            types: TYPES,
            scope: "rrset",
            status: true,
            remark: true,
            weight: true,
            min_ttl: 1,
            note: "管理公网域名。记录集内各值共用 TTL、启停状态、权重和备注。",
            ..Spec::new(
                "huawei",
                "华为云",
                vec![
                    Field::text("access_key_id", "Access Key ID"),
                    Field::secret("secret_access_key", "Secret Access Key"),
                ],
            )
        }
    }
    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        list(c, "/v2/zones", "zones")
            .await?
            .into_iter()
            .map(|row| {
                let mut z = Zone::new(path_id(string(&row["id"])?)?, string(&row["name"])?);
                z.count = number(&row["record_num"]);
                Ok(z)
            })
            .collect()
    }
    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let root = format!("/v2.1/zones/{}", path_id(&z.id)?);
        let rows = list(c, &format!("{root}/recordsets"), "recordsets").await?;
        let mut result = Listing {
            lines: lines(c, &root).await?,
            ..Listing::default()
        };
        for row in rows {
            add_set(z, row, &mut result)?;
        }
        Ok(result)
    }
    async fn apply(
        &self,
        c: &Client,
        z: &Zone,
        current: &Listing,
        change: Change<'_>,
    ) -> DnsResult<()> {
        let root = format!("/v2.1/zones/{}/recordsets", path_id(&z.id)?);
        let (before, after) = parts(change);
        let key = before.or(after).unwrap();
        if key.readonly || key.kind == "NS" && key.name == "@" {
            return Err(UNSUPPORTED);
        }
        if let Some(new) = after
            && current.records.iter().any(|r| {
                same_set(r, new) && same_data(r, new) && !before.is_some_and(|old| r.id == old.id)
            })
        {
            return Err(DUPLICATE);
        }
        // Weighted sets may share name, line and type. Never merge them by
        // name alone. If there's exactly one matching group, append to that.
        let mut target = before;
        if target.is_none() {
            let mut matches = current
                .records
                .iter()
                .filter(|r| same_set(key, r) && (key.weight.is_none() || key.weight == r.weight));
            if let Some(first) = matches.next() {
                if first.readonly || matches.any(|r| r.meta["id"] != first.meta["id"]) {
                    return Err(DnsError::Invalid("匹配到多个权重记录集，无法安全合并"));
                }
                target = Some(first);
            }
        }
        let Some(existing) = target else {
            let mut data = payload(z, key, vec![rdata(key)?])?;
            if !key.enabled {
                data["status"] = json!("DISABLE");
            }
            let response = request(c, "POST", &root, "", Some(data)).await?;
            string(&response["id"])?;
            return Ok(());
        };
        let id = path_id(string(&existing.meta["id"])?)?;
        let mut siblings = Vec::new();
        let mut found = false;
        for r in current.records.iter().filter(|r| r.meta["id"] == id) {
            if before == Some(r) {
                found = true;
                continue;
            }
            if r.readonly {
                return Err(UNSUPPORTED);
            }
            siblings.push(string(&r.meta["raw"])?.to_owned());
        }
        if before.is_some() && !found {
            return Err(STALE);
        }
        let result = if let Some(new) = after {
            if !siblings.is_empty()
                && (!same_set(existing, new)
                    || new.ttl != existing.ttl
                    || new.remark != existing.remark
                    || new.enabled != existing.enabled
                    || new.weight.is_some() && new.weight != existing.weight)
            {
                return Err(SHARED);
            }
            if new.enabled != existing.enabled {
                let data = json!({"status":if new.enabled{"ENABLE"}else{"DISABLE"}});
                request(
                    c,
                    "PUT",
                    &format!("/v2.1/recordsets/{id}/statuses/set"),
                    "",
                    Some(data),
                )
                .await?
            } else {
                siblings.push(rdata(new)?);
                let body = payload(z, new, siblings)?;
                request(c, "PUT", &format!("{root}/{id}"), "", Some(body)).await?
            }
        } else if siblings.is_empty() {
            request(c, "DELETE", &format!("{root}/{id}"), "", None).await?
        } else {
            let body = payload(z, existing, siblings)?;
            request(c, "PUT", &format!("{root}/{id}"), "", Some(body)).await?
        };
        if result["id"] != id {
            return Err(BAD_REPLY);
        }
        Ok(())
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
    fn canonical_path_ends_in_slash_for_sdk_signature() {
        let header = sign(
            &Client::new(keys(), false),
            "GET",
            "/v2/zones",
            "limit=500&offset=0",
            "",
            "20240102T030405Z",
        );
        assert!(header.ends_with(
            "Signature=13e4c0a203b1fc482de1b4d443465c0b63edaf68f43cca6c98021b49439d7c76"
        ));
    }
    #[tokio::test]
    async fn keeps_weight_and_other_values_when_deleting_one_huawei_record() {
        let list = json!({"recordsets":[{"id":"rr1","zone_id":"Z1","type":"MX","name":"example.com.","line":"Dianxin",
             "weight":0,"description":"mail","ttl":120,"status":"ACTIVE","records":["1 one.example.","10 two.example."]},
             {"id":"rr2","zone_id":"Z1","type":"A","name":"www.example.com.","line":"custom_2",
              "ttl":120,"status":"DISABLE","records":["192.0.2.1"]}],"metadata":{"total_count":2}});
        let (c,service)=fixture(keys(),vec![
            (200,json!({"zones":[{"name":"example.com.","id":"Z1"}],"metadata":{"total_count":1}}).to_string()),
            (200,list.to_string()),(200,json!({"lines":[{"line":"custom_2","line_name":"本地"}],"metadata":{"total_count":1}}).to_string()),
            (202,json!({"id":"rr1"}).to_string()),(202,json!({"id":"rr2"}).to_string())]).await;
        let z = &Huawei.zones(&c).await.unwrap()[0];
        let current = Huawei.records(&c, z).await.unwrap();
        assert_eq!(current.lines.last().unwrap().name, "本地");
        let first = &current.records[0];
        assert_eq!(first.priority, Some(1));
        let paused = Record {
            enabled: false,
            ..first.clone()
        };
        assert_eq!(
            Huawei
                .apply(
                    &c,
                    z,
                    &current,
                    Change::Update {
                        before: first,
                        after: &paused
                    }
                )
                .await,
            Err(SHARED)
        );
        Huawei
            .apply(&c, z, &current, Change::Delete(first))
            .await
            .unwrap();
        let before = &current.records[2];
        let after = Record {
            enabled: true,
            ..before.clone()
        };
        Huawei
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
        let requests = service.requests.lock().unwrap();
        assert_eq!(requests[3].method, "PUT");
        assert_eq!(requests[3].uri, "/v2.1/zones/Z1/recordsets/rr1");
        let body: Value = serde_json::from_str(&requests[3].body).unwrap();
        assert_eq!(body["records"], json!(["10 two.example."]));
        assert_eq!(body["weight"], 0);
        assert_eq!(body["description"], "mail");
        assert_eq!(requests[4].uri, "/v2.1/recordsets/rr2/statuses/set");
        assert_eq!(requests[4].body, r#"{"status":"ENABLE"}"#);
    }
}
