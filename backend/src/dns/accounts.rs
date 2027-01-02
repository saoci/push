//! Account verification always uses the adapter's zone-list call. Credentials
//! may be reused only for the same provider and the same configured endpoint.
use super::{
    service::{STALE, remote},
    vault::KEY_ERROR,
    *,
};
use crate::{
    Result, Shared, invalid,
    store::dns::{self as db, Account, ZoneRow},
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use tokio_postgres::Transaction;

#[derive(Serialize)]
pub struct Index {
    providers: Vec<Spec>,
    accounts: Vec<Account>,
    zones: Vec<ZoneRow>,
    allow_local: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Verify {
    id: Option<i64>,
    revision: Option<i64>,
    provider: String,
    config: Credentials,
    #[serde(default)]
    clear_secrets: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Save {
    name: String,
    provider: String,
    config: Credentials,
    #[serde(default)]
    clear_secrets: Vec<String>,
    revision: Option<i64>,
    #[serde(default = "yes")]
    notify: bool,
    channel_id: Option<i64>,
    #[serde(default)]
    watch: bool,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    revision: i64,
    group: String,
}

fn public(spec: &Spec, mut fields: Credentials) -> Credentials {
    fields.retain(|k, _| spec.fields.iter().any(|f| !f.secret && k == f.key));
    fields
}

pub async fn index(app: &Shared) -> Result<Index> {
    let (mut accounts, zones) = app.db.read(async |tx| db::index(tx).await).await?;
    let providers = providers().iter().map(|p| p.spec()).collect();
    if !accounts.is_empty() {
        let key = app.dns.key(false).await.ok();
        for a in &mut accounts {
            let spec = provider(&a.provider)?.spec();
            if let Some(fields) = key.as_ref().and_then(|k| k.credentials(a).ok()) {
                a.config = public(&spec, fields);
            } else {
                a.error = KEY_ERROR.1.into();
            }
        }
    }
    Ok(Index {
        providers,
        accounts,
        zones,
        allow_local: app.dns.local,
    })
}

fn valid_text(s: &str, len: usize) -> bool {
    s.chars().count() <= len && !s.chars().any(char::is_control)
}

fn endpoint(raw: &str, local: bool) -> Result<String> {
    let bad = invalid("请填写不含用户名、密钥、查询参数和片段的 DNS 服务地址");
    let url = url::Url::parse(raw).map_err(|_| invalid("DNS 服务地址无效"))?;
    if url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || raw.contains(['\\', '@'])
        || raw.chars().any(char::is_whitespace)
        || !raw.contains("://")
    {
        return Err(bad);
    }
    if !(url.scheme() == "https" || url.scheme() == "http" && local) {
        return Err(invalid(
            "DNS 服务地址必须使用 HTTPS，本地 HTTP 需开启 ALLOW_LOCAL_DNS",
        ));
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

fn fields(
    spec: &Spec,
    mut input: Credentials,
    old: Option<&Credentials>,
    clear: &[String],
    local: bool,
) -> Result<Credentials> {
    for name in clear {
        if old.is_none()
            || input.contains_key(name)
            || !spec
                .fields
                .iter()
                .any(|f| f.secret && f.optional && f.key == name)
        {
            return Err(invalid("只能单独清除已保存的可选密钥"));
        }
    }
    if input
        .keys()
        .any(|k| !spec.fields.iter().any(|f| f.key == k))
    {
        return Err(invalid("该服务商不支持此账号参数"));
    }
    let mut out = Credentials::new();
    if let Some(url) = input.get_mut("endpoint")
        && !url.trim().is_empty()
    {
        *url = endpoint(url.trim(), local)?;
    }
    let moved = old.is_some_and(|previous| {
        previous.get("endpoint").map_or("", String::as_str)
            != input.get("endpoint").map_or("", |s| s.trim())
    });
    for f in &spec.fields {
        if clear.iter().any(|name| name == f.key) {
            continue;
        }
        let mut value = input.remove(f.key).unwrap_or_default();
        if f.secret {
            if value.is_empty()
                && let Some(old) = old
            {
                if moved {
                    return Err(invalid("更改 DNS 服务地址时请重新填写全部密钥"));
                }
                value = old.get(f.key).cloned().unwrap_or_default();
            }
        } else {
            value = value.trim().to_owned();
        }
        if value.is_empty() && f.optional {
            continue;
        }
        if value.trim().is_empty() || !valid_text(&value, if f.secret { 8192 } else { 2048 }) {
            return Err(invalid("请检查 DNS 账号的必填项、长度和特殊字符"));
        }
        if !f.choices.is_empty() && !f.choices.iter().any(|(key, _)| *key == value) {
            return Err(invalid("请选择服务商支持的账号选项"));
        }
        out.insert(f.key.to_owned(), value);
    }
    Ok(out)
}

async fn saved(
    app: &Shared,
    id: Option<i64>,
    revision: Option<i64>,
    key: &str,
) -> Result<Option<Account>> {
    let Some(id) = id else {
        if revision.is_some() {
            return Err(invalid("新账号不能指定版本"));
        }
        return Ok(None);
    };
    let a = app.db.read(async |tx| db::account(tx, id).await).await?;
    if Some(a.revision) != revision {
        return Err(STALE);
    }
    if a.provider != key {
        return Err(invalid("已保存的账号不能更换服务商"));
    }
    Ok(Some(a))
}

async fn zones(p: &dyn Provider, fields: &Credentials, local: bool) -> DnsResult<Vec<Zone>> {
    let client = Client::new(fields.clone(), local);
    let mut zones = remote(p.zones(&client)).await?;
    if zones.len() > MAX_ITEMS {
        return Err(TOO_MANY);
    }
    let mut ids = HashSet::with_capacity(zones.len());
    for z in &mut zones {
        if z.id.trim().is_empty() || !valid_text(&z.id, 1024) || !ids.insert(&z.id) {
            return Err(BAD_REPLY);
        }
        let name = idna::domain_to_ascii(&z.name).map_err(|_| BAD_REPLY)?;
        if name.len() > 253
            || name.split('.').any(|part| {
                part.is_empty()
                    || part.len() > 63
                    || !part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            })
        {
            return Err(BAD_REPLY);
        }
        z.name = name.to_ascii_lowercase();
    }
    Ok(zones)
}

pub(super) async fn failure(
    app: &Shared,
    a: &Account,
    action: &str,
    zone: &str,
    err: DnsError,
) -> Result<()> {
    app.db
        .run(async |tx| {
            if db::account_error(tx, a.id, err.message()).await? {
                let id = db::start(tx, a, zone, action, &[], 0).await?;
                db::finish(tx, id, "failed", 0, err.message()).await?;
            }
            Ok(())
        })
        .await
}

async fn audit(tx: &Transaction<'_>, a: &Account, zone: &str, action: &str) -> Result<()> {
    let mut silent = a.clone();
    silent.notify = false;
    let id = db::start(tx, &silent, zone, action, &[], 0).await?;
    db::finish(tx, id, "success", 0, "").await
}

pub async fn verify(app: &Shared, input: Verify) -> Result<usize> {
    let _guard = app.dns.lock(input.id.unwrap_or_default()).await?;
    let p = provider(&input.provider)?;
    let previous = saved(app, input.id, input.revision, &input.provider).await?;
    let old = if let Some(a) = &previous {
        Some(app.dns.key(false).await?.credentials(a)?)
    } else {
        None
    };
    let config = fields(
        &p.spec(),
        input.config,
        old.as_ref(),
        &input.clear_secrets,
        app.dns.local,
    )?;
    let result = zones(p, &config, app.dns.local).await;
    // Testing an unsaved password must not mark a working account unhealthy.
    if let Some(a) = &previous
        && old.as_ref() == Some(&config)
    {
        match &result {
            Ok(_) => {
                app.db
                    .run(async |tx| db::account_error(tx, a.id, "").await)
                    .await?;
            }
            Err(err) => failure(app, a, "verify", "", *err).await?,
        }
    }
    Ok(result?.len())
}

pub async fn save(app: &Shared, id: Option<i64>, input: Save) -> Result<Account> {
    let name = input.name.trim();
    if name.is_empty() || !valid_text(name, 80) {
        return Err(invalid("账号名称应为 1 至 80 个字符"));
    }
    let _guard = app.dns.lock(id.unwrap_or_default()).await?;
    let p = provider(&input.provider)?;
    let spec = p.spec();
    let previous = saved(app, id, input.revision, &input.provider).await?;
    let anchor = if previous.is_none() {
        app.db.read(async |tx| db::first_account(tx).await).await?
    } else {
        None
    };
    let old = if let Some(a) = previous.as_ref() {
        Some(app.dns.key(false).await?.credentials(a)?)
    } else {
        None
    };
    let config = fields(
        &spec,
        input.config,
        old.as_ref(),
        &input.clear_secrets,
        app.dns.local,
    )?;
    let zones = zones(p, &config, app.dns.local).await?;
    // Re-check the key after the remote call and before saving any ciphertext.
    let key = app.dns.key(previous.is_none() && anchor.is_none()).await?;
    if let Some(a) = previous.as_ref().or(anchor.as_ref()) {
        key.credentials(a)?;
    }
    let reset = old.as_ref().is_some_and(|c| c != &config);
    let mut saved = app
        .db
        .run(async |tx| {
            let id = match id {
                Some(id) => id,
                None => db::next_account_id(tx).await?,
            };
            let a = Account {
                id,
                name: name.into(),
                provider: input.provider.clone(),
                secret: key.seal_credentials(id, &input.provider, &config)?,
                config: Credentials::new(),
                notify: input.notify,
                channel_id: input.channel_id,
                watch: input.watch,
                revision: input.revision.unwrap_or_default(),
                synced_at: None,
                error: String::new(),
            };
            let a = db::save(tx, &a, &zones, reset).await?;
            if a.watch && previous.as_ref().is_some_and(|prior| !prior.watch) {
                db::begin_watch(tx, a.id).await?;
            }
            audit(tx, &a, "", "account").await?;
            Ok(a)
        })
        .await?;
    saved.config = public(&spec, config);
    Ok(saved)
}

pub async fn sync(app: &Shared, id: i64) -> Result<usize> {
    let _guard = app.dns.lock(id).await?;
    let a = app.db.read(async |tx| db::account(tx, id).await).await?;
    let p = provider(&a.provider)?;
    let config = app.dns.key(false).await?.credentials(&a)?;
    let list = match zones(p, &config, app.dns.local).await {
        Ok(list) => list,
        Err(err) => {
            failure(app, &a, "sync", "", err).await?;
            return Err(err.into());
        }
    };
    app.db
        .run(async |tx| {
            db::sync(tx, &a, &list).await?;
            audit(tx, &a, "", "sync").await
        })
        .await?;
    Ok(list.len())
}

pub async fn remove(app: &Shared, id: i64, revision: i64) -> Result<()> {
    let _guard = app.dns.lock(id).await?;
    app.db
        .run(async |tx| {
            let a = db::account(tx, id).await?;
            db::remove(tx, id, revision).await?;
            audit(tx, &a, "", "account").await
        })
        .await
}

pub async fn group(app: &Shared, id: i64, input: Group) -> Result<()> {
    let group = input.group.trim();
    if !valid_text(group, 60) {
        return Err(invalid("分组名称最多 60 个字符"));
    }
    let account = app
        .db
        .read(async |tx| Ok(db::zone(tx, id).await?.account_id))
        .await?;
    let _guard = app.dns.lock(account).await?;
    app.db
        .run(async |tx| {
            let zone = db::zone(tx, id).await?;
            let a = db::account(tx, zone.account_id).await?;
            db::group(tx, id, input.revision, group).await?;
            audit(tx, &a, &zone.name, "account").await
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_session_token_is_preserved_until_explicitly_cleared() {
        let spec = provider("aws").unwrap().spec();
        let old = Credentials::from([
            ("access_key_id".into(), "key".into()),
            ("secret_access_key".into(), "secret".into()),
            ("session_token".into(), "temporary".into()),
        ]);
        let input = Credentials::from([("access_key_id".into(), "key".into())]);
        let parse = |input, clear: &[String]| fields(&spec, input, Some(&old), clear, false);
        assert_eq!(parse(input.clone(), &[]).unwrap(), old);
        let clear = ["session_token".to_owned()];
        let updated = parse(input.clone(), &clear).unwrap();
        assert_eq!(updated["secret_access_key"], "secret");
        assert!(!updated.contains_key("session_token"));
        assert!(parse(old.clone(), &clear).is_err());
        assert!(parse(input.clone(), &["secret_access_key".into()]).is_err());
        assert!(parse(input.clone(), &["unknown".into()]).is_err());
        assert!(fields(&spec, input, None, &clear, false).is_err());
    }
}
