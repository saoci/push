//! Technitium DNS Server HTTP API. All calls use form POST to keep tokens
//! out of URLs on versions predating Bearer authorization.
use super::structured::Format::Technitium as FORMAT;
use super::*;

pub(super) struct Technitium;
const TYPES: &[&str] = &[
    "A", "AAAA", "CNAME", "MX", "TXT", "NS", "SRV", "CAA", "PTR", "ANAME", "DNAME",
];
type Form = BTreeMap<String, String>;

async fn request(c: &Client, path: &str, mut form: Form) -> DnsResult<Value> {
    let root = c.get("endpoint").trim_end_matches('/');
    let root = root.strip_suffix("/api").unwrap_or(root);
    form.insert("token".into(), c.get("token").to_owned());
    let req = c
        .request("POST", &format!("{root}/api/zones/{path}"))
        .await?
        .bearer_auth(c.get("token"))
        .form(&form);
    let mut data = json_response(req).await?;
    match data["status"].as_str() {
        Some("ok") => Ok(data["response"].take()),
        Some("invalid-token") => Err(DnsError::Auth),
        Some("error") => Err(REJECTED),
        _ => Err(BAD_REPLY),
    }
}

fn add_values(form: &mut Form, r: &Record, new: bool) -> DnsResult<()> {
    let fields = FORMAT.encode(r)?;
    for (key, value) in fields.as_object().ok_or(INVALID_VALUE)? {
        // CNAME and DNAME are singletons. The update endpoint accepts the
        // replacement in the original field, not newCname or newDname.
        let name = if !new || matches!(r.kind.as_str(), "CNAME" | "DNAME") {
            key.clone()
        } else if key == "aname" {
            "newAName".into()
        } else {
            format!("new{}{}", key[..1].to_ascii_uppercase(), &key[1..])
        };
        form.insert(name, text(value));
    }
    Ok(())
}

fn form_for(z: &Zone, change: Change<'_>) -> DnsResult<(&'static str, Form)> {
    let (before, after) = parts(change);
    let key = before.or(after).unwrap();
    if key.readonly || !TYPES.contains(&key.kind.as_str()) {
        return Err(UNSUPPORTED);
    }
    let mut form = Form::from([
        ("domain".into(), z.fqdn(&key.name)),
        ("zone".into(), z.name.clone()),
        ("type".into(), key.kind.clone()),
    ]);
    add_values(&mut form, key, false)?;
    if let Some(old) = before
        && old.kind == "TXT"
    {
        if let Some(chunks) = old.meta["chunks"].as_array()
            && !chunks.is_empty()
        {
            let encoded = chunks
                .iter()
                .map(|v| v.as_str().ok_or(STALE))
                .collect::<DnsResult<Vec<_>>>()?
                .join(",");
            form.insert("characterStringsBase64".into(), encoded);
        } else if old.meta["split"] == true {
            form.insert("splitText".into(), "true".into());
        }
    }
    if let Some(new) = after {
        if key.kind != new.kind {
            return Err(DnsError::Invalid("Technitium 不支持直接更改记录类型"));
        }
        form.insert("ttl".into(), new.ttl.to_string());
        form.insert("comments".into(), new.remark.clone());
        if let Some(old) = before {
            if old.name != new.name {
                form.insert("newDomain".into(), z.fqdn(&new.name));
            }
            form.insert("disable".into(), (!new.enabled).to_string());
            if let Some(ttl) = number(&old.meta["expiry"]) {
                form.insert("expiryTtl".into(), ttl.to_string());
            }
            if let Some(glue) = old.meta["glue"].as_array() {
                let addresses = glue.iter().map(string).collect::<DnsResult<Vec<_>>>()?;
                form.insert("glue".into(), addresses.join(","));
            }
            // Preserve explicit TXT chunk boundaries on TTL or status edits.
            if old.kind != "TXT" || old.value != new.value {
                add_values(&mut form, new, true)?;
            }
        } else {
            form.insert("overwrite".into(), "false".into());
        }
    }
    let endpoint = match change {
        Change::Create(_) => "records/add",
        Change::Update { .. } => "records/update",
        Change::Delete(_) => "records/delete",
    };
    Ok((endpoint, form))
}

#[async_trait]
impl Provider for Technitium {
    fn spec(&self) -> Spec {
        Spec {
            status: true,
            remark: true,
            scope: "rrset",
            min_ttl: 1,
            types: TYPES,
            note: "填写 Technitium DNS Server 管理地址，可含 /api。仅可编辑主区域和转发区域。同组记录共用 TTL。",
            ..Spec::new(
                "technitium",
                "Technitium",
                vec![
                    Field::text("endpoint", "服务地址"),
                    Field::secret("token", "API Token"),
                ],
            )
        }
    }
    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        let data = request(c, "list", Form::new()).await?;
        let mut zones = Vec::new();
        for row in listing(&data["zones"])? {
            let name = row["name"].as_str().ok_or(BAD_REPLY)?;
            // An empty name represents the DNS root, outside the zone editor.
            if !name.is_empty() && name != "." {
                zones.push(Zone::new(name, name));
            }
        }
        Ok(zones)
    }
    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let data = request(
            c,
            "records/get",
            Form::from([
                ("domain".into(), z.name.clone()),
                ("zone".into(), z.name.clone()),
                ("listZone".into(), "true".into()),
            ]),
        )
        .await?;
        let zone = &data["zone"];
        if zone["name"]
            .as_str()
            .is_some_and(|v| !z.name.eq_ignore_ascii_case(v.trim_end_matches('.')))
        {
            return Err(BAD_REPLY);
        }
        let readonly = zone["internal"] == true
            || zone["type"]
                .as_str()
                .is_some_and(|v| !matches!(v, "Primary" | "Forwarder"));
        let signed = zone["type"] == "Primary"
            && matches!(
                zone["dnssecStatus"].as_str(),
                Some("SignedWithNSEC" | "SignedWithNSEC3")
            );
        let mut results = Listing {
            meta: json!({"locked":readonly}),
            ..Listing::default()
        };
        for row in listing(&data["records"])? {
            let kind = string(&row["type"])?;
            // A signed primary regenerates these on each mutation. They are
            // not user-managed members of the zone's record sets.
            if signed && matches!(kind, "RRSIG" | "NSEC" | "NSEC3") {
                continue;
            }
            let name = owner(z, string(&row["name"])?)?;
            let fields = &row["rData"];
            let mut r = Record {
                name,
                kind: kind.into(),
                ttl: number(&row["ttl"]).ok_or(BAD_REPLY)?,
                enabled: !row["disabled"].as_bool().ok_or(BAD_REPLY)?,
                remark: text(&row["comments"]),
                readonly: readonly || !TYPES.contains(&kind),
                meta: json!({"expiry":row["expiryTtl"],"glue":row["glueRecords"],
                    "chunks":fields["characterStringsBase64"],"split":fields["splitText"]}),
                ..Record::default()
            };
            FORMAT.parse(&mut r, fields)?;
            results.records.push(r);
        }
        Ok(results)
    }
    async fn apply(
        &self,
        c: &Client,
        z: &Zone,
        current: &Listing,
        change: Change<'_>,
    ) -> DnsResult<()> {
        if current.meta["locked"] == true {
            return Err(UNSUPPORTED);
        }
        let (before, after) = parts(change);
        if before.is_some_and(|r| !current.records.contains(r)) {
            return Err(STALE);
        }
        if let Some(new) = after
            && current.records.iter().any(|old| {
                same_set(old, new)
                    && before.is_none_or(|b| b.id != old.id)
                    && (same_data(old, new) || matches!(new.kind.as_str(), "CNAME" | "DNAME"))
            })
        {
            return Err(DUPLICATE);
        }
        let (endpoint, form) = form_for(z, change)?;
        request(c, endpoint, form).await.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dns::transport::test::fixture;
    fn keys() -> Credentials {
        [
            ("endpoint".into(), "https://dns.example.org/api".into()),
            ("token".into(), "secret".into()),
        ]
        .into()
    }

    #[tokio::test]
    async fn skips_generated_denial_proofs_and_signatures_only_for_signed_primaries() {
        let data = |zone_type| {
            json!({"status":"ok","response":{
                "zone":{"name":"example.org","type":zone_type,"dnssecStatus":"SignedWithNSEC3"},
                "records":(["NSEC3", "RRSIG", "DNSKEY"].map(|kind| json!({"name":"example.org",
                    "type":kind,"ttl":600,"disabled":false,"rData":{}})))
            }})
            .to_string()
        };
        let (c, _service) = fixture(
            keys(),
            vec![(200, data("Primary")), (200, data("Secondary"))],
        )
        .await;
        let zone = Zone::new("example.org", "example.org");
        let rows = Technitium.records(&c, &zone).await.unwrap().records;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, "DNSKEY");
        assert!(rows[0].readonly);
        assert_eq!(
            Technitium.records(&c, &zone).await.unwrap().records.len(),
            3
        );
    }

    #[tokio::test]
    async fn preserves_ttl_expiry_comments_and_matching_txt_chunks_on_disable() {
        let data = json!({"status":"ok","response":{"zone":{"name":"example.org","type":"Primary"},
            "records":[{"name":"example.org","type":"TXT","ttl":900,"expiryTtl":7200,"comments":"keep",
                "disabled":false,"rData":{"text":"hello","characterStringsBase64":["aGU=","bGxv"]}}]}});
        let (c, service) = fixture(
            keys(),
            vec![
                (
                    200,
                    json!({"status":"ok","response":{"zones":[{"name":"example.org"}]}})
                        .to_string(),
                ),
                (200, data.to_string()),
                (200, r#"{"status":"ok"}"#.into()),
                (200, r#"{"status":"invalid-token"}"#.into()),
            ],
        )
        .await;
        let zone = &Technitium.zones(&c).await.unwrap()[0];
        let current = Technitium.records(&c, zone).await.unwrap();
        let before = &current.records[0];
        let paused = Record {
            enabled: false,
            ..before.clone()
        };
        Technitium
            .apply(
                &c,
                zone,
                &current,
                Change::Update {
                    before,
                    after: &paused,
                },
            )
            .await
            .unwrap();
        assert_eq!(
            Technitium
                .apply(&c, zone, &current, Change::Delete(before))
                .await,
            Err(DnsError::Auth)
        );
        let req = service.requests.lock().unwrap();
        assert_eq!(req[2].uri, "/api/zones/records/update");
        assert_eq!(req[2].headers["Authorization"], "Bearer secret");
        let fields: Form = serde_urlencoded::from_str(&req[2].body).unwrap();
        assert_eq!(fields["characterStringsBase64"], "aGU=,bGxv");
        assert!(!fields.contains_key("newText"));
        assert_eq!(fields["ttl"], "900");
        assert_eq!(fields["expiryTtl"], "7200");
        assert_eq!(fields["comments"], "keep");
        assert_eq!(fields["disable"], "true");
    }

    #[test]
    fn cname_updates_send_the_actual_replacement() {
        let old = Record {
            kind: "CNAME".into(),
            name: "www".into(),
            value: "old.example.org".into(),
            ..Record::default()
        };
        let new = Record {
            value: "new.example.org".into(),
            ..old.clone()
        };
        let (_, fields) = form_for(
            &Zone::new("z", "example.org"),
            Change::Update {
                before: &old,
                after: &new,
            },
        )
        .unwrap();
        assert_eq!(fields["cname"], "new.example.org");
    }
}
