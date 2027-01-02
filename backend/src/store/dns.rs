//! Local DNS bindings, encrypted snapshots and a durable audit/outbox.
//! The caller owns the per-account operation lock. No provider or delivery
//! network call runs inside a transaction.
use super::{dispatch, now, settings};
use crate::{
    Error, Result,
    dns::{Credentials, MAX_ITEMS, Zone},
    input::Input,
    internal, invalid,
};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use tokio_postgres::{Row, Transaction};

mod changes;
pub mod expiry;
mod notifications;
pub use changes::{Detail, Filter, finish, history, interrupt, pending, progress, start};
pub use notifications::start_worker;

#[cfg(test)]
mod tests;

const STALE: Error = Error(StatusCode::CONFLICT, "DNS 配置已更改，请刷新后重试");
const NO_ACCOUNT: Error = Error(StatusCode::NOT_FOUND, "DNS 账号不存在");
const NO_ZONE: Error = Error(StatusCode::NOT_FOUND, "DNS 域名不存在");
const INTERVAL: i64 = 900;

#[derive(Clone, Serialize)]
pub struct Account {
    pub id: i64,
    pub name: String,
    pub provider: String,
    /// Only the caller can populate the safe, public subset for display.
    pub config: Credentials,
    #[serde(skip)]
    pub secret: Vec<u8>,
    pub notify: bool,
    pub channel_id: Option<i64>,
    pub watch: bool,
    pub selection: Option<Vec<String>>,
    pub revision: i64,
    pub synced_at: Option<i64>,
    pub error: String,
}

impl Account {
    fn read(row: &Row) -> Result<Self> {
        Ok(Self {
            id: row.try_get("id")?,
            name: row.try_get("name")?,
            provider: row.try_get("provider")?,
            config: Credentials::new(),
            secret: row.try_get("secret")?,
            notify: row.try_get("notify")?,
            channel_id: row.try_get("channel_id")?,
            watch: row.try_get("watch")?,
            selection: row.try_get("selection")?,
            revision: row.try_get("revision")?,
            synced_at: row.try_get("synced_at")?,
            error: row.try_get("error")?,
        })
    }
}

#[derive(Clone, Serialize)]
pub struct ZoneRow {
    pub id: i64,
    pub account_id: i64,
    #[serde(skip)]
    pub remote_id: String,
    pub name: String,
    pub group: String,
    pub remark: String,
    pub manual_dates: bool,
    pub registered_at: Option<i64>,
    pub expires_at: Option<i64>,
    pub checked_at: Option<i64>,
    pub rdap_pending: bool,
    pub rdap_error: String,
    pub expiry_notify: bool,
    pub count: Option<u32>,
    pub synced_at: Option<i64>,
    #[serde(skip)]
    pub watch_ready: bool,
    pub revision: i64,
}

impl ZoneRow {
    fn read(row: &Row) -> Result<Self> {
        Ok(Self {
            id: row.try_get("id")?,
            account_id: row.try_get("account_id")?,
            remote_id: row.try_get("remote_id")?,
            name: row.try_get("name")?,
            group: row.try_get("group_name")?,
            remark: row.try_get("remark")?,
            manual_dates: row.try_get("manual_dates")?,
            registered_at: row.try_get("registered_at")?,
            expires_at: row.try_get("expires_at")?,
            checked_at: row.try_get("checked_at")?,
            rdap_pending: row.try_get("rdap_pending")?,
            rdap_error: row.try_get("rdap_error")?,
            expiry_notify: row.try_get("expiry_notify")?,
            count: row
                .try_get::<_, Option<i64>>("record_count")?
                .map(u32::try_from)
                .transpose()
                .map_err(|_| internal("DNS 记录数量无效"))?,
            synced_at: row.try_get("synced_at")?,
            watch_ready: row.try_get("watch_ready")?,
            revision: row.try_get("revision")?,
        })
    }
}

pub async fn index(db: &Transaction<'_>) -> Result<(Vec<Account>, Vec<ZoneRow>)> {
    let (accounts, zones) = tokio::try_join!(
        db.query("SELECT * FROM dns_accounts ORDER BY id", &[]),
        db.query("SELECT * FROM dns_zones ORDER BY name,account_id,id", &[])
    )?;
    Ok((
        accounts.iter().map(Account::read).collect::<Result<_>>()?,
        zones.iter().map(ZoneRow::read).collect::<Result<_>>()?,
    ))
}

pub async fn account(db: &Transaction<'_>, id: i64) -> Result<Account> {
    let row = db
        .query_opt("SELECT * FROM dns_accounts WHERE id=$1", &[&id])
        .await?
        .ok_or(NO_ACCOUNT)?;
    Account::read(&row)
}

/// Check the encryption key against an existing credential without reading
/// all encrypted accounts or exposing any fields to a caller's logs.
pub async fn first_account(db: &Transaction<'_>) -> Result<Option<Account>> {
    db.query_opt("SELECT * FROM dns_accounts ORDER BY id LIMIT 1", &[])
        .await?
        .as_ref()
        .map(Account::read)
        .transpose()
}

pub async fn zone(db: &Transaction<'_>, id: i64) -> Result<ZoneRow> {
    let row = db
        .query_opt("SELECT * FROM dns_zones WHERE id=$1", &[&id])
        .await?
        .ok_or(NO_ZONE)?;
    ZoneRow::read(&row)
}

pub async fn next_account_id(db: &Transaction<'_>) -> Result<i64> {
    Ok(db
        .query_one(
            "SELECT nextval(pg_get_serial_sequence('dns_accounts','id'))",
            &[],
        )
        .await?
        .try_get(0)?)
}

pub async fn save(
    db: &Transaction<'_>,
    a: &Account,
    zones: &[Zone],
    reset: bool,
) -> Result<Account> {
    if a.notify {
        let persist = settings::read_settings(db).await?.persist;
        let plan = Input {
            content: "DNS 变更通知".into(),
            ..Input::default()
        }
        .normalize(false)?;
        dispatch::resolve(db, a.channel_id, &plan, persist).await?;
    } else if let Some(id) = a.channel_id {
        // Even an inactive fixed route must never silently fall back to default.
        super::by_id(db, id).await?;
    }
    let at = now();
    let args: &[&(dyn tokio_postgres::types::ToSql + Sync)] = &[
        &a.id,
        &a.name,
        &a.provider,
        &a.secret,
        &a.notify,
        &a.channel_id,
        &a.watch,
        &at,
        &a.selection,
        &a.revision,
    ];
    let saved = if a.revision == 0 {
        db.query_opt(
            "INSERT INTO dns_accounts(id,name,provider,secret,notify,channel_id,watch,synced_at,selection)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)
             ON CONFLICT(name) DO NOTHING RETURNING *",
            &args[..9],
        )
        .await?
        .ok_or(Error(StatusCode::CONFLICT, "DNS 账号名称已存在"))?
    } else {
        db.query_opt(
            "UPDATE dns_accounts SET name=$2,secret=$4,notify=$5,channel_id=$6,
             watch=$7,synced_at=$8,selection=$9,revision=revision+1,error=''
             WHERE id=$1 AND provider=$3 AND revision=$10 RETURNING *",
            args,
        )
        .await?
        .ok_or(STALE)?
    };
    replace_zones(db, a.id, zones, reset).await?;
    Account::read(&saved)
}

pub async fn remove(db: &Transaction<'_>, id: i64, revision: i64) -> Result<()> {
    if db
        .execute(
            "DELETE FROM dns_accounts WHERE id=$1 AND revision=$2",
            &[&id, &revision],
        )
        .await?
        == 0
    {
        return Err(STALE);
    }
    Ok(())
}

pub async fn group(
    db: &Transaction<'_>,
    id: i64,
    revision: i64,
    group: &str,
    remark: Option<&str>,
    expiry_notify: Option<bool>,
) -> Result<()> {
    if db
        .execute(
            "UPDATE dns_zones SET group_name=$3,remark=COALESCE($4,remark),
             expiry_notify=COALESCE($5,expiry_notify),revision=revision+1 WHERE id=$1 AND revision=$2",
            &[&id, &revision, &group, &remark, &expiry_notify],
        )
        .await?
        == 0
    {
        return Err(STALE);
    }
    Ok(())
}

pub async fn sync(db: &Transaction<'_>, a: &Account, zones: &[Zone]) -> Result<()> {
    if db
        .execute(
            "UPDATE dns_accounts SET synced_at=$1,error='' WHERE id=$2 AND revision=$3",
            &[&now(), &a.id, &a.revision],
        )
        .await?
        == 0
    {
        return Err(STALE);
    }
    replace_zones(db, a.id, zones, false).await
}

/// Use one account-scoped input relation for the diff. The three operations
/// affect disjoint keys. An unchanged zone with a snapshot keeps the count from
/// the snapshot, since providers sometimes report set counts instead.
async fn replace_zones(db: &Transaction<'_>, id: i64, zones: &[Zone], reset: bool) -> Result<()> {
    let mut seen = HashSet::new();
    if zones.len() > MAX_ITEMS
        || zones
            .iter()
            .any(|zone| zone.id.is_empty() || zone.name.is_empty() || !seen.insert(&zone.id))
    {
        return Err(invalid("DNS 服务商域名列表不完整或编号重复，请重新同步"));
    }
    let ids: Vec<_> = zones.iter().map(|z| z.id.as_str()).collect();
    let names: Vec<_> = zones.iter().map(|z| z.name.as_str()).collect();
    let counts: Vec<_> = zones.iter().map(|z| z.count.map(i64::from)).collect();
    db.execute(
        "WITH incoming AS (
            SELECT * FROM unnest($2::text[], $3::text[], $4::bigint[]) AS s(remote_id,name,n)
         ), removed AS (
            DELETE FROM dns_zones z WHERE z.account_id=$1
              AND NOT EXISTS(SELECT FROM incoming i WHERE i.remote_id=z.remote_id)
         ), added AS (
            INSERT INTO dns_zones(account_id,remote_id,name,record_count,rdap_pending)
            SELECT $1,i.remote_id,i.name,i.n,TRUE FROM incoming i
            WHERE NOT EXISTS(SELECT FROM dns_zones z WHERE z.account_id=$1 AND z.remote_id=i.remote_id)
         ), changed AS (
            UPDATE dns_zones z SET name=i.name,record_count=i.n,
              manual_dates=z.name=i.name AND z.manual_dates,
              registered_at=CASE WHEN z.name=i.name THEN z.registered_at END,
              expires_at=CASE WHEN z.name=i.name THEN z.expires_at END,
              checked_at=CASE WHEN z.name=i.name THEN z.checked_at END,
              rdap_pending=z.name<>i.name OR z.rdap_pending,
              rdap_error=CASE WHEN z.name=i.name THEN z.rdap_error ELSE '' END,
              expiry_stage=CASE WHEN z.name=i.name THEN z.expiry_stage END,
              expiry_notify=z.name=i.name AND z.expiry_notify,
              rdap_next=CASE WHEN z.name=i.name THEN z.rdap_next ELSE 0 END,
              remark=CASE WHEN z.name<>i.name THEN '' ELSE z.remark END,
              group_name=CASE WHEN z.name<>i.name THEN '' ELSE z.group_name END,
              revision=z.revision+CASE WHEN $5 OR z.name<>i.name THEN 1 ELSE 0 END,
              watch_ready=FALSE,
              next_at=CASE WHEN $5 OR z.name<>i.name THEN 0 ELSE z.next_at END,
              synced_at=NULL
            FROM incoming i WHERE z.account_id=$1 AND z.remote_id=i.remote_id
              AND ($5 OR z.name<>i.name OR (z.synced_at IS NULL AND z.record_count IS DISTINCT FROM i.n))
            RETURNING z.id
         )
         DELETE FROM dns_records r USING changed WHERE r.zone_id=changed.id",
        &[&id, &ids, &names, &counts, &reset],
    ).await?;
    Ok(())
}

// Only safe application messages are accepted. Drop obvious transport bodies
// or URLs defensively instead of retaining them in the UI and notifications.
fn public_error(error: &str) -> &str {
    if error.len() > 1024
        || error.chars().any(char::is_control)
        || error.contains("://")
        || error.contains(['=', '{', '}', '<', '>'])
        || error.to_ascii_lowercase().contains("bearer ")
    {
        "DNS 请求未完成，请核对服务商记录"
    } else {
        error
    }
}

pub async fn account_error(db: &Transaction<'_>, id: i64, error: &str) -> Result<bool> {
    Ok(db
        .execute(
            "UPDATE dns_accounts SET error=$2 WHERE id=$1 AND error<>$2",
            &[&id, &public_error(error)],
        )
        .await?
        != 0)
}

pub async fn snapshot(db: &Transaction<'_>, zone_id: i64) -> Result<Option<Vec<u8>>> {
    Ok(db
        .query_opt(
            "SELECT snapshot FROM dns_records WHERE zone_id=$1",
            &[&zone_id],
        )
        .await?
        .map(|row| row.try_get(0))
        .transpose()?)
}

// Re-enabling a watch starts a new observation period. Keep the previous
// snapshot for offline display until a successful read replaces it.
pub async fn begin_watch(db: &Transaction<'_>, account_id: i64) -> Result<()> {
    db.execute(
        "UPDATE dns_zones SET watch_ready=FALSE,next_at=0 WHERE account_id=$1",
        &[&account_id],
    )
    .await?;
    Ok(())
}

pub async fn store_snapshot(
    db: &Transaction<'_>,
    zone_id: i64,
    bytes: &[u8],
    count: u32,
    at: i64,
) -> Result<()> {
    let updated = db
        .execute(
            "WITH saved AS (
            UPDATE dns_zones SET record_count=$2,synced_at=$3,next_at=$4,watch_ready=TRUE
            WHERE id=$1 RETURNING id
         )
         INSERT INTO dns_records(zone_id,snapshot) SELECT id,$5 FROM saved
         ON CONFLICT(zone_id) DO UPDATE SET snapshot=excluded.snapshot",
            &[&zone_id, &i64::from(count), &at, &(at + INTERVAL), &bytes],
        )
        .await?;
    if updated == 0 {
        return Err(NO_ZONE);
    }
    Ok(())
}

pub async fn due(db: &Transaction<'_>, limit: i64) -> Result<Vec<i64>> {
    let at = now();
    let rows = db.query(
        "WITH chosen AS (
            SELECT z.id,z.next_at FROM dns_zones z JOIN dns_accounts a ON a.id=z.account_id
            WHERE a.watch AND z.next_at<=$1 ORDER BY z.next_at,z.id LIMIT $2 FOR UPDATE OF z SKIP LOCKED
         ), reserved AS (
            UPDATE dns_zones z SET next_at=$3 FROM chosen c WHERE z.id=c.id RETURNING z.id
         )
         SELECT id FROM chosen JOIN reserved USING(id) ORDER BY next_at,id",
        &[&at, &limit.max(0), &(at + INTERVAL)],
    ).await?;
    rows.iter().map(|row| Ok(row.try_get(0)?)).collect()
}
