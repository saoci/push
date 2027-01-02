//! Amazon Route 53 REST-XML, API version 2013-04-01.
use super::*;
use quick_xml::escape::escape as xml;
use serde::{Deserialize, de::DeserializeOwned};

pub(super) struct Route53;
const HOST: &str = "route53.amazonaws.com";
const ROOT: &str = "/2013-04-01/hostedzone";
const TYPES: &[&str] = &[
    "A", "AAAA", "CNAME", "MX", "TXT", "NS", "PTR", "SRV", "CAA", "NAPTR", "DS",
];

fn authorization(
    c: &Client,
    method: &str,
    path: &str,
    query: &str,
    body: &str,
    date: &str,
) -> String {
    let day = &date[..8];
    let mut headers = format!("host:{HOST}\nx-amz-date:{date}\n");
    let mut signed = "host;x-amz-date".to_string();
    if !c.get("session_token").is_empty() {
        headers.push_str(&format!(
            "x-amz-security-token:{}\n",
            c.get("session_token")
        ));
        signed.push_str(";x-amz-security-token");
    }
    let canonical = format!(
        "{method}\n{path}\n{query}\n{headers}\n{signed}\n{}",
        sha256(body)
    );
    let scope = format!("{day}/us-east-1/route53/aws4_request");
    let msg = format!("AWS4-HMAC-SHA256\n{date}\n{scope}\n{}", sha256(canonical));
    let mut key = format!("AWS4{}", c.get("secret_access_key")).into_bytes();
    for part in scope.split('/') {
        key = hmac256(key, part);
    }
    let sig = hex::encode(hmac256(key, msg));
    format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed}, Signature={sig}",
        c.get("access_key_id")
    )
}

async fn request<T: DeserializeOwned>(
    c: &Client,
    path: &str,
    params: &BTreeMap<&str, String>,
    body: &str,
) -> DnsResult<T> {
    let query = params
        .iter()
        .map(|(k, v)| format!("{k}={}", escape(v)))
        .collect::<Vec<_>>()
        .join("&");
    let method = if body.is_empty() { "GET" } else { "POST" };
    let date = utc().format("%Y%m%dT%H%M%SZ").to_string();
    let mut url = format!("https://{HOST}{path}");
    if !query.is_empty() {
        url.push('?');
        url.push_str(&query);
    }
    let mut req = c
        .request(method, &url)
        .await?
        .header("X-Amz-Date", &date)
        .header(
            "Authorization",
            authorization(c, method, path, &query, body, &date),
        );
    if !c.get("session_token").is_empty() {
        req = req.header("X-Amz-Security-Token", c.get("session_token"));
    }
    if !body.is_empty() {
        req = req
            .header("Content-Type", "application/xml")
            .body(body.to_owned());
    }
    let reply = send(req).await?;
    quick_xml::de::from_str(&reply.body).map_err(|_| BAD_REPLY)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ZonesPage {
    hosted_zones: Zones,
    is_truncated: bool,
    next_marker: Option<String>,
}
#[derive(Deserialize)]
struct Zones {
    #[serde(default, rename = "HostedZone")]
    zones: Vec<HostedZone>,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct HostedZone {
    id: String,
    name: String,
    resource_record_set_count: Option<u32>,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RecordsPage {
    resource_record_sets: Sets,
    is_truncated: bool,
    next_record_name: Option<String>,
    next_record_type: Option<String>,
    next_record_identifier: Option<String>,
}
#[derive(Deserialize)]
struct Sets {
    #[serde(default, rename = "ResourceRecordSet")]
    sets: Vec<Set>,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Set {
    name: String,
    #[serde(rename = "Type")]
    kind: String,
    #[serde(rename = "TTL")]
    ttl: Option<u32>,
    resource_records: Option<Values>,
    set_identifier: Option<String>,
    alias_target: Option<Alias>,
    health_check_id: Option<String>,
    traffic_policy_instance_id: Option<String>,
    multi_value_answer: Option<bool>,
    weight: Option<u32>,
}
#[derive(Deserialize)]
struct Alias {
    #[serde(rename = "DNSName")]
    target: String,
}
#[derive(Deserialize)]
struct Values {
    #[serde(rename = "ResourceRecord")]
    values: Vec<Data>,
}
#[derive(Deserialize)]
struct Data {
    #[serde(rename = "Value")]
    value: String,
}
#[derive(Deserialize)]
struct Changed {
    #[serde(rename = "ChangeInfo")]
    info: ChangeInfo,
}
#[derive(Deserialize)]
struct ChangeInfo {
    #[serde(rename = "Status")]
    status: String,
}

fn add_set(z: &Zone, set: Set, rows: &mut Vec<Record>) -> DnsResult<()> {
    let name = owner(z, &set.name.replace("\\052", "*"))?;
    let locked = set.set_identifier.is_some()
        || set.alias_target.is_some()
        || set.health_check_id.is_some()
        || set.traffic_policy_instance_id.is_some()
        || set.multi_value_answer.unwrap_or_default()
        || set.weight.is_some()
        || !TYPES.contains(&set.kind.as_str())
        || (name == "@" && set.kind == "NS");
    let values = match (set.resource_records, set.alias_target) {
        (Some(data), None) if set.ttl.is_some() => data.values,
        (None, Some(alias)) => vec![Data {
            value: alias.target,
        }],
        _ => return Err(BAD_REPLY),
    };
    if rows.len() + values.len() > MAX_ITEMS {
        return Err(TOO_MANY);
    }
    for Data { value: raw } in values {
        let parsed = decode_rdata(&set.kind, &raw, TxtFormat::Route53);
        let readonly = locked || parsed.is_err();
        let (value, priority) = parsed.unwrap_or_else(|_| (raw.clone(), None));
        let mut r = Record {
            kind: set.kind.clone(),
            name: name.clone(),
            value,
            priority,
            ttl: set.ttl.unwrap_or_default(),
            readonly,
            meta: json!(raw),
            ..Record::default()
        };
        r.id = if let Some(identifier) = &set.set_identifier {
            sha256(format!("{}:{identifier}", r.stable_id()))
        } else {
            r.stable_id()
        };
        rows.push(r);
    }
    Ok(())
}

fn change_xml(action: &str, z: &Zone, key: &Record, values: &[String]) -> String {
    let name = format!("{}.", z.fqdn(&key.name));
    let mut s = format!(
        "<Change><Action>{action}</Action><ResourceRecordSet><Name>{}</Name><Type>{}</Type><TTL>{}</TTL><ResourceRecords>",
        xml(&name),
        xml(&key.kind),
        key.ttl
    );
    for value in values {
        s.push_str(&format!(
            "<ResourceRecord><Value>{}</Value></ResourceRecord>",
            xml(value)
        ));
    }
    s.push_str("</ResourceRecords></ResourceRecordSet></Change>");
    s
}

fn raw(records: &[&Record]) -> DnsResult<Vec<String>> {
    records
        .iter()
        .map(|r| r.meta.as_str().map(str::to_owned).ok_or(STALE))
        .collect()
}

fn changes(z: &Zone, current: &Listing, change: Change<'_>) -> DnsResult<String> {
    // Route 53 validates the original values in DELETE and applies a change
    // batch atomically. A concurrent outside edit fails instead of being lost
    // to an unconditional UPSERT. Rename and type changes use the same batch.
    let mut remove = String::new();
    let mut add = String::new();
    for edit in plan(current, change)? {
        if edit.key.name == "@" && edit.key.kind == "NS" {
            return Err(UNSUPPORTED);
        }
        if let Some(first) = edit.original.first() {
            remove.push_str(&change_xml("DELETE", z, first, &raw(&edit.original)?));
        }
        let mut values = raw(&edit.retained)?;
        if let Some(new) = edit.insert {
            // Retain TXT character-string boundaries and escapes on TTL-only
            // edits and renames. Only the server-supplied row has trusted meta.
            let value = match change {
                Change::Update { before, .. }
                    if before.kind == new.kind && same_data(before, new) =>
                {
                    before.meta.as_str().ok_or(STALE)?.to_owned()
                }
                _ => encode_rdata(new, TxtFormat::Route53)?,
            };
            values.push(value);
        }
        if !values.is_empty() {
            add.push_str(&change_xml(
                "CREATE",
                z,
                edit.insert.unwrap_or(edit.key),
                &values,
            ));
        }
    }
    Ok(format!(
        r#"<ChangeResourceRecordSetsRequest xmlns="https://route53.amazonaws.com/doc/2013-04-01/"><ChangeBatch><Changes>{remove}{add}</Changes></ChangeBatch></ChangeResourceRecordSetsRequest>"#
    ))
}

#[async_trait]
impl Provider for Route53 {
    fn spec(&self) -> Spec {
        Spec {
            scope: "rrset",
            types: TYPES,
            min_ttl: 1,
            note: "支持简单路由。别名、健康检查和复杂路由仅供查看。同名同类型的记录共用 TTL。",
            ..Spec::new(
                "aws",
                "AWS Route 53",
                vec![
                    Field::text("access_key_id", "Access Key ID"),
                    Field::secret("secret_access_key", "Secret Access Key"),
                    Field::secret("session_token", "Session Token").optional(),
                ],
            )
        }
    }
    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        let mut query = BTreeMap::from([("maxitems", "100".into())]);
        let mut zones = Vec::new();
        for _ in 0..MAX_PAGES {
            let page: ZonesPage = request(c, ROOT, &query, "").await?;
            if zones.len() + page.hosted_zones.zones.len() > MAX_ITEMS {
                return Err(TOO_MANY);
            }
            for row in page.hosted_zones.zones {
                let id = path_id(row.id.trim_start_matches("/hostedzone/"))?;
                let mut zone = Zone::new(id, row.name);
                zone.count = row.resource_record_set_count;
                zones.push(zone);
            }
            if !page.is_truncated {
                return Ok(zones);
            }
            let next = page
                .next_marker
                .filter(|s| !s.is_empty())
                .ok_or(BAD_REPLY)?;
            if query.get("marker") == Some(&next) {
                return Err(TOO_MANY);
            }
            query.insert("marker", next);
        }
        Err(TOO_MANY)
    }
    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let path = format!("{ROOT}/{}/rrset", path_id(&z.id)?);
        let mut query = BTreeMap::from([("maxitems", "300".into())]);
        let mut result = Listing::default();
        for _ in 0..MAX_PAGES {
            let page: RecordsPage = request(c, &path, &query, "").await?;
            for set in page.resource_record_sets.sets {
                add_set(z, set, &mut result.records)?;
            }
            if !page.is_truncated {
                return Ok(result);
            }
            let mut next = BTreeMap::from([
                ("maxitems", "300".to_string()),
                ("name", page.next_record_name.ok_or(BAD_REPLY)?),
                ("type", page.next_record_type.ok_or(BAD_REPLY)?),
            ]);
            if let Some(id) = page.next_record_identifier {
                next.insert("identifier", id);
            }
            if next == query {
                return Err(TOO_MANY);
            }
            query = next;
        }
        Err(TOO_MANY)
    }
    async fn apply(
        &self,
        c: &Client,
        z: &Zone,
        current: &Listing,
        change: Change<'_>,
    ) -> DnsResult<()> {
        let path = format!("{ROOT}/{}/rrset", path_id(&z.id)?);
        let body = changes(z, current, change)?;
        let result: Changed = request(c, &path, &BTreeMap::new(), &body).await?;
        match result.info.status.as_str() {
            "PENDING" | "INSYNC" => Ok(()),
            _ => Err(BAD_REPLY),
        }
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
    fn txt_escapes_are_octal_and_ttl_edits_preserve_the_original_chunks() {
        let raw = r#""a\040\052" "\303\251""#;
        let (value, _) = decode_rdata("TXT", raw, TxtFormat::Route53).unwrap();
        assert_eq!(value, "a *é");
        let before = Record {
            kind: "TXT".into(),
            name: "@".into(),
            id: "id".into(),
            value,
            meta: json!(raw),
            ..Record::default()
        };
        assert_eq!(
            encode_rdata(&before, TxtFormat::Route53).unwrap(),
            r#""a *\303\251""#
        );
        assert!(decode_rdata("TXT", r#""\088""#, TxtFormat::Route53).is_err());
        assert!(decode_rdata("TXT", r#""\377""#, TxtFormat::Route53).is_err());
        let after = Record {
            ttl: before.ttl + 1,
            ..before.clone()
        };
        let current = Listing {
            records: vec![before.clone()],
            ..Listing::default()
        };
        let payload = changes(
            &Zone::new("Z", "example.org"),
            &current,
            Change::Update {
                before: &before,
                after: &after,
            },
        )
        .unwrap();
        assert_eq!(payload.matches(xml(raw).as_ref()).count(), 2);
    }

    #[test]
    fn signs_the_global_route53_endpoint_in_us_east_1() {
        let header = authorization(
            &Client::new(keys(), false),
            "GET",
            ROOT,
            "maxitems=100",
            "",
            "20240102T030405Z",
        );
        assert!(header.ends_with(
            "Signature=6da4ec5f039443acb304afb2c55f5d57d73bf08aeea6732303b3744b0da77566"
        ));
    }

    #[tokio::test]
    async fn paginates_and_replaces_set_conditionally_in_one_batch() {
        let page1 = "<ListHostedZonesResponse><HostedZones/><IsTruncated>true</IsTruncated><NextMarker>zone</NextMarker></ListHostedZonesResponse>";
        let page2 = "<ListHostedZonesResponse><HostedZones><HostedZone><Id>/hostedzone/Z1</Id><Name>example.com.</Name><ResourceRecordSetCount>3</ResourceRecordSetCount></HostedZone></HostedZones><IsTruncated>false</IsTruncated></ListHostedZonesResponse>";
        let page3 = r#"<ListResourceRecordSetsResponse xmlns="https://route53.amazonaws.com/doc/2013-04-01/"><ResourceRecordSets><ResourceRecordSet><Name>example.com.</Name><Type>TXT</Type><TTL>300</TTL><ResourceRecords><ResourceRecord><Value>"v=spf1" " mx"</Value></ResourceRecord><ResourceRecord><Value>"abc"</Value></ResourceRecord></ResourceRecords></ResourceRecordSet></ResourceRecordSets><IsTruncated>true</IsTruncated><NextRecordName>\052.example.com.</NextRecordName><NextRecordType>A</NextRecordType><NextRecordIdentifier>test case</NextRecordIdentifier></ListResourceRecordSetsResponse>"#;
        let page4 = r#"<ListResourceRecordSetsResponse><ResourceRecordSets><ResourceRecordSet><Name>\052.example.com.</Name><Type>A</Type><SetIdentifier>test case</SetIdentifier><AliasTarget><DNSName>target.example.com.</DNSName></AliasTarget></ResourceRecordSet></ResourceRecordSets><IsTruncated>false</IsTruncated></ListResourceRecordSetsResponse>"#;
        let done = "<ChangeResourceRecordSetsResponse><ChangeInfo><Status>PENDING</Status></ChangeInfo></ChangeResourceRecordSetsResponse>";
        let (c, service) = fixture(
            keys(),
            [page1, page2, page3, page4, done]
                .into_iter()
                .map(|s| (200, s.into()))
                .collect(),
        )
        .await;
        let z = &Route53.zones(&c).await.unwrap()[0];
        assert_eq!(z.id, "Z1");
        let current = Route53.records(&c, z).await.unwrap();
        assert!(current.records[2].readonly);
        assert_eq!(current.records[2].name, "*");
        let before = &current.records[1];
        let after = Record {
            value: "a & b".into(),
            ..before.clone()
        };
        Route53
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
        let req = service.requests.lock().unwrap();
        assert!(
            req[0].headers["authorization"]
                .to_str()
                .unwrap()
                .contains("us-east-1/route53/aws4_request")
        );
        assert_eq!(
            req[1].uri,
            "/2013-04-01/hostedzone?marker=zone&maxitems=100"
        );
        assert_eq!(
            req[3].uri,
            "/2013-04-01/hostedzone/Z1/rrset?identifier=test%20case&maxitems=300&name=%5C052.example.com.&type=A"
        );
        assert_eq!(req[4].method, "POST");
        let body = &req[4].body;
        assert_eq!(body.matches("v=spf1").count(), 2);
        assert_eq!(body.matches("abc").count(), 1);
        assert!(body.contains("a &amp; b"));
        assert!(body.contains("<Action>DELETE</Action>"));
        assert!(body.contains("<Action>CREATE</Action>"));
    }

    #[tokio::test]
    async fn rejects_incomplete_pages() {
        let (c, _service) = fixture(
            keys(),
            vec![(
                200,
                "<Z><HostedZones/><IsTruncated>true</IsTruncated></Z>".into(),
            )],
        )
        .await;
        assert_eq!(Route53.zones(&c).await.unwrap_err(), BAD_REPLY);
    }
}
