//! PowerDNS Authoritative HTTP API v1 — changes are made to complete RRsets.
use super::*;

pub(super) struct PowerDns;
const TYPES: &[&str] = &[
    "A", "AAAA", "CNAME", "MX", "TXT", "NS", "PTR", "SRV", "CAA", "ALIAS",
];

async fn request(
    c: &Client,
    method: &str,
    zone: Option<&Zone>,
) -> DnsResult<reqwest::RequestBuilder> {
    let base = c.get("endpoint").trim_end_matches('/');
    let root = base.strip_suffix("/api/v1").unwrap_or(base);
    let server = match c.get("server_id") {
        "" => "localhost",
        id => path_id(id)?,
    };
    let mut path = format!("{root}/api/v1/servers/{server}/zones");
    if let Some(z) = zone {
        if matches!(z.id.as_str(), "" | "." | "..") {
            return Err(BAD_REPLY);
        }
        path.push('/');
        path.push_str(&escape(&z.id));
    }
    Ok(c.request(method, &path)
        .await?
        .header("X-API-Key", c.get("api_key")))
}

fn records(z: &Zone, data: &Value) -> DnsResult<Listing> {
    let mut result = Listing {
        meta: json!({}),
        ..Listing::default()
    };
    let secondary = matches!(data["kind"].as_str(), Some("Slave" | "Secondary"));
    for set in listing(&data["rrsets"])? {
        let name = owner(z, string(&set["name"])?)?;
        let kind = string(&set["type"])?;
        let ttl = number(&set["ttl"]).ok_or(BAD_REPLY)?;
        let key = format!("{name}|{kind}");
        if result.meta.get(&key).is_some() {
            return Err(BAD_REPLY);
        }
        result.meta[&key] = set["comments"].clone();
        let remark = text(&set["comments"][0]["content"]);
        let rows = listing(&set["records"])?;
        if result.records.len() + rows.len() > MAX_ITEMS {
            return Err(TOO_MANY);
        }
        for record in rows {
            let raw = record["content"].as_str().ok_or(BAD_REPLY)?;
            let decoded = read_rdata(kind, raw);
            let readonly = secondary
                || !TYPES.contains(&kind)
                || decoded.is_err()
                || (name == "@" && kind == "NS");
            let (value, priority) = decoded.unwrap_or_else(|_| (raw.to_owned(), None));
            let mut r = Record {
                name: name.clone(),
                kind: kind.into(),
                ttl,
                priority,
                value,
                readonly,
                remark: remark.clone(),
                enabled: !record["disabled"].as_bool().ok_or(BAD_REPLY)?,
                meta: record.clone(),
                ..Record::default()
            };
            r.id = r.stable_id();
            result.records.push(r);
        }
    }
    if secondary {
        result.meta["secondary"] = json!(true);
    }
    Ok(result)
}

fn patch(z: &Zone, current: &Listing, edit: SetEdit<'_>) -> DnsResult<Value> {
    let key = edit.key;
    if key.kind == "NS" && key.name == "@" {
        return Err(UNSUPPORTED);
    }
    let fqdn = format!("{}.", z.fqdn(&key.name));
    let mut rows: Vec<_> = edit.retained.into_iter().map(|r| r.meta.clone()).collect();
    if let Some(new) = edit.insert {
        let mut row = current
            .records
            .iter()
            .find(|old| old.id == new.id && old.kind == new.kind && same_data(old, new))
            .map(|r| r.meta.clone())
            .map_or_else(
                || Ok(json!({"content":encode_rdata(new, TxtFormat::PowerDns)?})),
                Ok,
            )?;
        row["disabled"] = json!(!new.enabled);
        rows.push(row);
    }
    let comments = &current.meta[format!("{}|{}", key.name, key.kind)];
    let old_remark = text(&comments[0]["content"]);
    let remark = edit.insert.map_or(&old_remark, |r| &r.remark);
    if rows.is_empty() {
        return Ok(json!({"name":fqdn,"type":key.kind,"changetype":"DELETE"}));
    }
    let mut data = json!({"name":fqdn,"type":key.kind,"changetype":"REPLACE",
        "ttl":edit.insert.unwrap_or(key).ttl,"records":rows});
    // Omitting comments preserves all existing comments, including their
    // accounts and timestamps. Avoid silently replacing a multi-line discussion.
    if *remark != old_remark {
        if comments.as_array().is_some_and(|v| v.len() > 1) {
            return Err(SHARED);
        }
        data["comments"] = if remark.is_empty() {
            json!([])
        } else {
            json!([{"content":remark,"account":""}])
        };
    }
    Ok(data)
}

#[async_trait]
impl Provider for PowerDns {
    fn spec(&self) -> Spec {
        Spec {
            types: TYPES,
            scope: "rrset",
            status: true,
            remark: true,
            min_ttl: 1,
            note: "填写 PowerDNS Authoritative 的服务地址，可含 /api/v1。服务编号默认 localhost，同组记录共用 TTL 和备注。",
            ..Spec::new(
                "powerdns",
                "PowerDNS",
                vec![
                    Field::text("endpoint", "服务地址"),
                    Field::secret("api_key", "API Key"),
                    Field::text("server_id", "服务编号").optional(),
                ],
            )
        }
    }
    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        let data = json_response(request(c, "GET", None).await?).await?;
        listing(&data)?
            .iter()
            .map(|v| Ok(Zone::new(string(&v["id"])?, string(&v["name"])?)))
            .collect()
    }
    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let data = json_response(request(c, "GET", Some(z)).await?).await?;
        if data["name"]
            .as_str()
            .is_some_and(|n| !n.trim_end_matches('.').eq_ignore_ascii_case(&z.name))
        {
            return Err(BAD_REPLY);
        }
        records(z, &data)
    }
    async fn apply(
        &self,
        c: &Client,
        z: &Zone,
        current: &Listing,
        change: Change<'_>,
    ) -> DnsResult<()> {
        if current.meta["secondary"] == true {
            return Err(UNSUPPORTED);
        }
        let sets = plan(current, change)?
            .into_iter()
            .map(|edit| patch(z, current, edit))
            .collect::<DnsResult<Vec<_>>>()?;
        let req = request(c, "PATCH", Some(z))
            .await?
            .json(&json!({"rrsets":sets}));
        let response = send(req).await?;
        if response.status != 204 || !response.body.is_empty() {
            return Err(BAD_REPLY);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dns::transport::test::fixture;

    fn credentials() -> Credentials {
        [
            (
                "endpoint".into(),
                "https://pdns.example.com/proxy/api/v1/".into(),
            ),
            ("api_key".into(), "secret".into()),
        ]
        .into()
    }

    #[tokio::test]
    async fn modifies_only_one_value_preserving_disabled_sibling_and_comments() {
        let data = json!({"rrsets":[{"name":"www.example.org.","type":"A","ttl":300,
            "comments":[{"content":"web","account":"x"},{"content":"extra"}],
            "records":[{"content":"192.0.2.1","disabled":false},{"content":"192.0.2.2","disabled":true}]}]});
        let (c, service) = fixture(
            credentials(),
            vec![
                (
                    200,
                    r#"[{"id":"example.org.","name":"example.org."}]"#.into(),
                ),
                (200, data.to_string()),
                (204, "".into()),
                (204, "".into()),
                (204, "".into()),
            ],
        )
        .await;
        let z = &PowerDns.zones(&c).await.unwrap()[0];
        let current = PowerDns.records(&c, z).await.unwrap();
        let before = &current.records[0];
        let after = Record {
            value: "192.0.2.3".into(),
            ..before.clone()
        };
        PowerDns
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
        PowerDns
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
        PowerDns
            .apply(&c, z, &current, Change::Delete(before))
            .await
            .unwrap();
        let req = service.requests.lock().unwrap();
        assert_eq!(req[0].headers["X-API-Key"], "secret");
        assert_eq!(
            req[2].uri,
            "/proxy/api/v1/servers/localhost/zones/example.org."
        );
        assert_eq!(req[2].method, "PATCH");
        let at =
            |i: usize| serde_json::from_str::<Value>(&req[i].body).unwrap()["rrsets"][0].clone();
        assert!(at(2).get("comments").is_none());
        assert_eq!(at(2)["records"][0], data["rrsets"][0]["records"][1]);
        assert_eq!(at(2)["records"][1]["content"], "192.0.2.3");
        assert_eq!(at(3)["records"][1]["disabled"], true);
        assert_eq!(at(4)["records"], json!([data["rrsets"][0]["records"][1]]));
    }

    #[tokio::test]
    async fn non_ascii_txt_uses_decimal_utf8_escapes_and_255_byte_chunks() {
        let (c, service) = fixture(credentials(), vec![(204, "".into())]).await;
        let zone = Zone::new("example.org.", "example.org");
        let txt = Record {
            kind: "TXT".into(),
            value: format!("验证 \"a\" \\ 值\t{}", "x".repeat(280)),
            ..Record::default()
        };
        PowerDns
            .apply(&c, &zone, &Listing::default(), Change::Create(&txt))
            .await
            .unwrap();
        let body: Value = serde_json::from_str(&service.requests.lock().unwrap()[0].body).unwrap();
        let raw = body["rrsets"][0]["records"][0]["content"].as_str().unwrap();
        assert!(raw.is_ascii());
        assert!(raw.starts_with(r#""\233\170\140\232\175\129 "#));
        assert!(raw.contains(r#"\009"#));
        assert!(raw.contains("\" \""));
        assert_eq!(read_rdata("TXT", raw).unwrap().0, txt.value);
    }

    #[tokio::test]
    async fn rejects_error_disguised_as_success() {
        let (c, _service) =
            fixture(credentials(), vec![(200, r#"{"error":"denied"}"#.into())]).await;
        let record = Record {
            value: "192.0.2.1".into(),
            ..Record::default()
        };
        assert_eq!(
            PowerDns
                .apply(
                    &c,
                    &Zone::new("zone", "example.org"),
                    &Listing::default(),
                    Change::Create(&record)
                )
                .await,
            Err(BAD_REPLY)
        );
    }
}
