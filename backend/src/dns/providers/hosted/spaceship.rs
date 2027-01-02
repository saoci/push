//! Spaceship matches records by RDATA, not by ID. PUT appends or changes
//! a matching TTL. Changing a value therefore requires a second exact DELETE.
use super::structured::Format::Spaceship as FORMAT;
use super::*;

pub(super) struct Spaceship;
const TYPES: &[&str] = &[
    "A", "AAAA", "CNAME", "MX", "TXT", "NS", "SRV", "CAA", "PTR", "ALIAS",
];

async fn request(c: &Client, method: &str, path: &str) -> DnsResult<reqwest::RequestBuilder> {
    Ok(
        c.request(method, &format!("https://spaceship.dev/api/v1{path}"))
            .await?
            .header("X-API-Key", c.get("api_key"))
            .header("X-API-Secret", c.get("api_secret")),
    )
}

async fn list(c: &Client, path: &str) -> DnsResult<Vec<Value>> {
    pages("items", "/total", |offset| async move {
        json_response(
            request(c, "GET", path)
                .await?
                .query(&[("take", 100), ("skip", offset)]),
        )
        .await
    })
    .await
}

fn item(r: &Record, add: bool) -> DnsResult<Value> {
    let mut data = FORMAT.encode(r)?;
    data["type"] = json!(r.kind);
    data["name"] = json!(r.name);
    if add {
        data["ttl"] = json!(r.ttl);
    }
    Ok(data)
}

async fn write(c: &Client, path: &str, method: &str, payload: Value) -> DnsResult<()> {
    let result = send(request(c, method, path).await?.json(&payload)).await?;
    if result.status == 204 && result.body.is_empty() {
        Ok(())
    } else {
        Err(BAD_REPLY)
    }
}

fn matches(r: &Record, other: &Record) -> bool {
    same_set(r, other)
        && r.priority == other.priority
        && (if r.kind == "TXT" {
            r.value == other.value
        } else {
            r.value.eq_ignore_ascii_case(&other.value)
        })
}

#[async_trait]
impl Provider for Spaceship {
    fn spec(&self) -> Spec {
        Spec {
            types: TYPES,
            note: "仅支持自定义解析记录。修改值时先新增再删除旧记录，若存在冲突将停止。",
            ..Spec::new(
                "spaceship",
                "Spaceship",
                vec![
                    Field::secret("api_key", "API Key"),
                    Field::secret("api_secret", "API Secret"),
                ],
            )
        }
    }
    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        list(c, "/domains")
            .await?
            .iter()
            .map(|row| {
                let name = string(&row["name"])?;
                Ok(Zone::new(name, name))
            })
            .collect()
    }
    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let mut current = Listing::default();
        for row in list(c, &format!("/dns/records/{}", path_id(&z.name)?)).await? {
            let kind = string(&row["type"])?;
            let mut r = Record {
                name: string(&row["name"])?.to_ascii_lowercase(),
                kind: kind.into(),
                ttl: number(&row["ttl"]).ok_or(BAD_REPLY)?,
                readonly: !TYPES.contains(&kind)
                    || row["group"]["type"].as_str().is_some_and(|s| s != "custom"),
                ..Record::default()
            };
            FORMAT.parse(&mut r, &row)?;
            current.records.push(r);
        }
        Ok(current)
    }
    async fn apply(
        &self,
        c: &Client,
        z: &Zone,
        current: &Listing,
        change: Change<'_>,
    ) -> DnsResult<()> {
        let path = format!("/dns/records/{}", path_id(&z.name)?);
        let (before, after) = parts(change);
        if let Some(old) = before {
            if old.readonly {
                return Err(UNSUPPORTED);
            }
            if !current.records.contains(old) {
                return Err(STALE);
            }
            if current.records.iter().filter(|r| matches(r, old)).count() != 1 {
                return Err(DUPLICATE);
            }
        }
        // Build both payloads before making any change. Never force removal
        // of a conflicting record from a provider-managed record group.
        let remove = before
            .filter(|old| after.is_none_or(|r| !matches(old, r)))
            .map(|old| item(old, false))
            .transpose()?;
        if let Some(new) = after {
            if current
                .records
                .iter()
                .any(|other| before.is_none_or(|old| old.id != other.id) && matches(new, other))
            {
                return Err(DUPLICATE);
            }
            write(
                c,
                &path,
                "PUT",
                json!({"force":false,"items":[item(new,true)?]}),
            )
            .await?;
        }
        if let Some(old) = remove {
            let result = write(c, &path, "DELETE", json!([old])).await;
            if after.is_some() && result.is_err() {
                return Err(DnsError::Unknown(
                    "已提交新记录，旧记录删除结果未确认，请重新读取核对",
                ));
            }
            result?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dns::transport::test::fixture;

    #[tokio::test]
    async fn exact_delete_only_after_insert_and_partial_failure_is_unknown() {
        let keys = Credentials::from([
            ("api_key".into(), "one".into()),
            ("api_secret".into(), "two".into()),
        ]);
        let page = json!({"items":[{"type":"TXT","name":"@","value":"token|One","ttl":600,"group":{"type":"custom"}}],"total":1});
        let (c, service) = fixture(
            keys,
            vec![
                (
                    200,
                    json!({"items":[{"name":"example.net"}],"total":2}).to_string(),
                ),
                (
                    200,
                    json!({"items":[{"name":"other.net"}],"total":2}).to_string(),
                ),
                (200, page.to_string()),
                (204, "".into()),
                (422, "{}".into()),
                (422, "{}".into()),
            ],
        )
        .await;
        let z = &Spaceship.zones(&c).await.unwrap()[0];
        let current = Spaceship.records(&c, z).await.unwrap();
        let before = &current.records[0];
        let after = Record {
            value: "token|one".into(),
            ..before.clone()
        };
        let edit = Change::Update {
            before,
            after: &after,
        };
        assert!(matches!(
            Spaceship.apply(&c, z, &current, edit).await,
            Err(DnsError::Unknown(_))
        ));
        assert!(matches!(
            Spaceship.apply(&c, z, &current, edit).await,
            Err(DnsError::Rejected(_))
        ));
        let req = service.requests.lock().unwrap();
        assert_eq!(req[1].uri, "/api/v1/domains?take=100&skip=1");
        assert_eq!(req[3].method, "PUT");
        assert_eq!(req[3].headers["x-api-secret"], "two");
        assert_eq!(
            serde_json::from_str::<Value>(&req[3].body).unwrap(),
            json!({"force":false,"items":[{"type":"TXT","name":"@","value":"token|one","ttl":600}]})
        );
        assert_eq!(req[4].method, "DELETE");
        assert_eq!(
            serde_json::from_str::<Value>(&req[4].body).unwrap(),
            json!([{"name":"@","type":"TXT","value":"token|One"}])
        );
        assert_eq!(req.len(), 6);
    }

    #[tokio::test]
    async fn ttl_only_update_is_one_put() {
        let (c, service) = fixture(Credentials::new(), vec![(204, "".into())]).await;
        let before = Record {
            id: "1".into(),
            kind: "CNAME".into(),
            value: "example.net".into(),
            ..Record::default()
        };
        let after = Record {
            ttl: 120,
            ..before.clone()
        };
        let current = Listing {
            records: vec![before.clone()],
            ..Listing::default()
        };
        Spaceship
            .apply(
                &c,
                &Zone::new("zone", "example.org"),
                &current,
                Change::Update {
                    before: &before,
                    after: &after,
                },
            )
            .await
            .unwrap();
        assert_eq!(service.requests.lock().unwrap().len(), 1);
    }
}
