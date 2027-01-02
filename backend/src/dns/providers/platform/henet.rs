//! HE's general-purpose management UI is an HTML form, unlike its restricted
//! dynamic record API. Log in only on the fixed HTTPS origin. A login form,
//! challenge or unrecognized page is never an empty snapshot or write receipt.
use super::*;
use reqwest::header::{COOKIE, HeaderMap, REFERER, SET_COOKIE};
use scraper::{ElementRef, Html, Selector};
use std::collections::BTreeMap;

pub(super) struct HeNet;
const BASE: &str = "https://dns.he.net/";
const EDIT: &str = "https://dns.he.net/index.cgi";
const SUPPORTED: &[&str] = &[
    "A", "AAAA", "CNAME", "MX", "TXT", "NS", "SRV", "CAA", "ALIAS", "PTR",
];

fn cookies(jar: &mut BTreeMap<String, String>, headers: &HeaderMap) -> DnsResult<String> {
    for raw in headers.get_all(SET_COOKIE) {
        let first = raw
            .to_str()
            .map_err(|_| BAD_REPLY)?
            .split(';')
            .next()
            .ok_or(BAD_REPLY)?;
        let (name, value) = first.split_once('=').ok_or(BAD_REPLY)?;
        if !name.is_empty() {
            jar.insert(name.to_owned(), value.to_owned());
        }
    }
    Ok(jar
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("; "))
}

fn check_login(doc: &Html) -> DnsResult<()> {
    let login = Selector::parse(
        "input[name=pass],input[type=password],input[name=captcha],input[autocomplete=one-time-code]",
    )
    .unwrap();
    if doc.select(&login).next().is_some() {
        return Err(DnsError::Auth);
    }
    Ok(())
}

fn parse_zones(html: &str) -> DnsResult<Vec<Zone>> {
    let doc = Html::parse_document(html);
    check_login(&doc)?;
    let buttons =
        Selector::parse("[name][value][onclick*='delete_dom('],img[alt=delete][value][name]")
            .unwrap();
    let anchors = Selector::parse("a[href*='hosted_dns_zoneid=']").unwrap();
    let mut seen = BTreeMap::new();
    for button in doc.select(&buttons) {
        let id = button.attr("value").ok_or(BAD_REPLY)?;
        numeric_id(id)?;
        let name = button.attr("name").ok_or(BAD_REPLY)?;
        seen.insert(id.to_owned(), Zone::new(id, name));
    }
    let base = url::Url::parse(BASE).unwrap();
    for link in doc.select(&anchors) {
        let url = base
            .join(link.attr("href").unwrap_or_default())
            .map_err(|_| BAD_REPLY)?;
        let Some((_, id)) = url.query_pairs().find(|(k, _)| k == "hosted_dns_zoneid") else {
            continue;
        };
        let name = link.text().collect::<String>();
        let name = name.trim();
        if name.contains('.') && !name.contains(char::is_whitespace) {
            numeric_id(&id)?;
            seen.entry(id.to_string())
                .or_insert_with(|| Zone::new(id.as_ref(), name));
        }
    }
    if seen.len() > MAX_ITEMS {
        return Err(TOO_MANY);
    }
    if seen.is_empty() && !(html.contains("hosted_dns_zoneid") && html.contains("logout")) {
        return Err(DnsError::Auth);
    }
    Ok(seen.into_values().collect())
}

async fn login(c: &Client) -> DnsResult<(String, Vec<Zone>)> {
    let mut jar = BTreeMap::new();
    let first = send(c.request("GET", BASE).await?).await?;
    let initial = cookies(&mut jar, &first.headers)?;
    let req = c
        .request("POST", BASE)
        .await?
        .header(REFERER, BASE)
        .header(COOKIE, initial)
        .form(&[("email", c.get("username")), ("pass", c.get("password"))]);
    let res = send(req).await?;
    let auth = cookies(&mut jar, &res.headers)?;
    let zones = parse_zones(&res.body)?;
    if auth.is_empty() {
        return Err(DnsError::Auth);
    }
    Ok((auth, zones))
}

async fn edit(c: &Client, z: &Zone, method: &str) -> DnsResult<reqwest::RequestBuilder> {
    numeric_id(&z.id)?;
    let cookie = c
        .session
        .get_or_try_init(|| async {
            let (cookie, zones) = login(c).await?;
            if !zones
                .iter()
                .any(|zone| zone.id == z.id && zone.name == z.name)
            {
                return Err(DnsError::Auth);
            }
            Ok(cookie)
        })
        .await?;
    Ok(c.request(method, EDIT)
        .await?
        .header(REFERER, BASE)
        .header(COOKIE, cookie))
}

fn cell_text(element: ElementRef<'_>) -> String {
    if let Some(value) = element.attr("data").filter(|s| !s.is_empty()) {
        return value.to_string();
    }
    element.text().collect::<String>().trim().to_string()
}

fn parse_records(html: &str, z: &Zone) -> DnsResult<Vec<Record>> {
    let doc = Html::parse_document(html);
    check_login(&doc)?;
    let rows = Selector::parse("tr.dns_tr").unwrap();
    let cells = Selector::parse("td").unwrap();
    let icon = Selector::parse("img[data]").unwrap();
    let mut records = Vec::new();
    for row in doc.select(&rows) {
        if records.len() >= MAX_ITEMS {
            return Err(TOO_MANY);
        }
        // Preserve empty cells. HE uses one for priority on non-MX rows.
        let columns: Vec<_> = row.select(&cells).collect();
        let id_at = columns
            .iter()
            .take(3)
            .position(|td| numeric_id(&cell_text(*td)).is_ok());
        let (id, first) = if let Some(i) = id_at {
            (cell_text(columns[i]), i + 1)
        } else {
            let id = row.attr("id").ok_or(BAD_REPLY)?;
            numeric_id(id)?;
            let host_at = columns
                .iter()
                .position(|td| {
                    let name = cell_text(*td);
                    name == z.name || name.ends_with(&format!(".{}", z.name))
                })
                .ok_or(BAD_REPLY)?;
            (id.to_owned(), host_at)
        };
        let get = |delta: usize| columns.get(first + delta).copied().ok_or(BAD_REPLY);
        let host = cell_text(get(0)?);
        if host.is_empty() {
            return Err(BAD_REPLY);
        }
        let type_cell = get(1)?;
        let kind = type_cell
            .select(&icon)
            .find_map(|img| img.attr("data"))
            .map(str::to_owned)
            .unwrap_or_else(|| cell_text(type_cell))
            .to_ascii_uppercase();
        let ttl = cell_text(get(2)?).parse().map_err(|_| BAD_REPLY)?;
        let priority = if kind == "MX" {
            Some(cell_text(get(3)?).parse().map_err(|_| BAD_REPLY)?)
        } else {
            None
        };
        let mut value = cell_text(get(4)?);
        if kind == "TXT"
            && let Some(inner) = value.strip_prefix('"').and_then(|s| s.strip_suffix('"'))
        {
            value = inner.to_string()
        }
        let enabled = !row.value().classes().any(|class| class == "disabled")
            && row.attr("disabled").is_none();
        let readonly = !enabled
            || !SUPPORTED.contains(&kind.as_str())
            || row.value().classes().any(|s| s == "dynamic");
        records.push(Record {
            id,
            name: z.relative(&host),
            kind,
            ttl,
            priority,
            value,
            enabled,
            readonly,
            ..Default::default()
        })
    }
    if records.is_empty()
        && !(html.contains("hosted_dns_editrecord") && html.contains("hosted_dns_zoneid"))
    {
        return Err(BAD_REPLY);
    }
    Ok(records)
}

fn check_receipt(html: &str, expected: &str) -> DnsResult<()> {
    let doc = Html::parse_document(html);
    check_login(&doc)?;
    // A TXT record containing a success phrase must not count as a receipt.
    let messages =
        Selector::parse("#dns_err, #dns_success, #dns_status, .success, .message, .warn, .error")
            .unwrap();
    for element in doc.select(&messages) {
        let text = element.text().collect::<String>();
        if text.trim_start().starts_with(expected) {
            return Ok(());
        }
        if !text.trim().is_empty() {
            return Err(REJECTED);
        }
    }
    if html.trim().starts_with(expected) {
        return Ok(());
    }
    Err(BAD_REPLY)
}

#[async_trait]
impl Provider for HeNet {
    fn spec(&self) -> Spec {
        Spec {
            types: SUPPORTED,
            min_ttl: 300,
            note: "使用 HE DNS 网页账号。页面结构变化、验证码或二次验证可能中断连接。请在 HE 管理动态解析记录。",
            ..Spec::new(
                "henet",
                "HE DNS",
                vec![
                    Field::text("username", "用户名"),
                    Field::secret("password", "密码"),
                ],
            )
        }
    }

    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>> {
        let (cookie, zones) = login(c).await?;
        let _ = c.session.set(cookie);
        Ok(zones)
    }

    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing> {
        let req = edit(c, z, "GET").await?.query(&[
            ("hosted_dns_zoneid", z.id.as_str()),
            ("menu", "edit_zone"),
            ("hosted_dns_editzone", ""),
        ]);
        let html = send(req).await?.body;
        let records = parse_records(&html, z)?;
        Ok(Listing {
            records,
            ..Default::default()
        })
    }

    async fn apply(&self, c: &Client, z: &Zone, _: &Listing, change: Change<'_>) -> DnsResult<()> {
        let mut p = json!({"menu":"edit_zone","hosted_dns_zoneid":z.id,"hosted_dns_editzone":"1"});
        let expected = match change {
            Change::Delete(r) => {
                p["hosted_dns_recordid"] = json!(numeric_id(&r.id)?);
                p["hosted_dns_delrecord"] = json!(1);
                p["hosted_dns_delconfirm"] = json!("delete");
                "Successfully removed record"
            }
            Change::Create(r) | Change::Update { after: r, .. } => {
                let priority = r.priority.map(|n| n.to_string()).unwrap_or_default();
                p["account"] = json!("");
                p["Type"] = json!(r.kind);
                p["Priority"] = json!(priority);
                p["Name"] = json!(z.fqdn(&r.name));
                p["Content"] = json!(r.value);
                p["TTL"] = json!(r.ttl);
                if let Change::Update { before, .. } = change {
                    p["hosted_dns_recordid"] = json!(numeric_id(&before.id)?);
                    p["hosted_dns_editrecord"] = json!("Update");
                    "Successfully updated record"
                } else {
                    p["hosted_dns_recordid"] = json!("");
                    p["hosted_dns_editrecord"] = json!("Submit");
                    "Successfully added new record"
                }
            }
        };
        let req = edit(c, z, "POST").await?.form(&p);
        check_receipt(&send(req).await?.body, expected)
    }
}
