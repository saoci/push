//! Keep registration metadata independent of DNS record snapshots and versions.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    id: i64,
    revision: i64,
    account_revision: i64,
}

pub async fn set_notify(tx: &Transaction<'_>, zones: &[Target], enabled: bool) -> Result<u64> {
    if zones.is_empty() || zones.len() > 10_000 {
        return Err(invalid("每次请选择 1 至 10000 个域名"));
    }
    let mut seen = HashSet::new();
    let mut ids = Vec::with_capacity(zones.len());
    let mut revisions = Vec::with_capacity(zones.len());
    let mut accounts = Vec::with_capacity(zones.len());
    for z in zones {
        if z.id <= 0 || z.revision <= 0 || z.account_revision <= 0 || !seen.insert(z.id) {
            return Err(invalid("请检查域名编号和版本，不能重复提交同一域名"));
        }
        ids.push(z.id);
        revisions.push(z.revision);
        accounts.push(z.account_revision);
    }
    // Check both revisions against the same snapshot as the update. Paused
    // reminders can always be turned off. Preserve the last delivered stage.
    let updated = tx.execute(
        "WITH targets AS (
           SELECT * FROM unnest($1::bigint[], $2::bigint[], $3::bigint[]) AS t(id,rev,account_rev)
         ), changed AS (
           UPDATE dns_zones z SET expiry_notify=$4,revision=z.revision+1
           FROM targets t, dns_accounts a
           WHERE z.id=t.id AND z.revision=t.rev AND a.id=z.account_id AND a.revision=t.account_rev
             AND z.expiry_notify<>$4 AND (NOT $4 OR (a.notify AND z.expires_at IS NOT NULL))
           RETURNING z.account_id,a.name AS account,a.provider,z.name AS zone
         )
         INSERT INTO dns_changes(account_id,account,provider,zone,action,status,total,details,record_names)
         SELECT account_id,account,provider,zone,'zone','success',0,'[]','' FROM changed",
        &[&ids,&revisions,&accounts,&enabled],
    ).await?;
    Ok(updated)
}

pub async fn queue(tx: &Transaction<'_>, ids: &[i64]) -> Result<u64> {
    if ids.is_empty() || ids.len() > MAX_ITEMS || ids.iter().any(|id| *id <= 0) {
        return Err(invalid("请选择 1 至 50000 个域名"));
    }
    Ok(tx
        .execute(
            "UPDATE dns_zones SET rdap_pending=TRUE,rdap_error=''
         WHERE id=ANY($1) AND NOT manual_dates AND NOT rdap_pending",
            &[&ids],
        )
        .await?)
}

// One worker per Gateway. Keep the flag set until the result commits so a
// restart can resume unfinished work, including in-flight lookups.
pub async fn pending(tx: &Transaction<'_>) -> Result<Vec<ZoneRow>> {
    tx.query(
        "SELECT * FROM dns_zones WHERE rdap_pending AND NOT manual_dates ORDER BY id LIMIT 3",
        &[],
    )
    .await?
    .iter()
    .map(ZoneRow::read)
    .collect()
}

pub async fn failed(tx: &Transaction<'_>, zone: &ZoneRow, reason: &str) -> Result<()> {
    tx.execute(
        "UPDATE dns_zones SET rdap_pending=FALSE,rdap_error=$4,rdap_next=$5
         WHERE id=$1 AND name=$2 AND revision=$3 AND rdap_pending AND NOT manual_dates",
        &[
            &zone.id,
            &zone.name,
            &zone.revision,
            &reason,
            &(now() + 3600),
        ],
    )
    .await?;
    Ok(())
}

pub async fn save_dates(
    tx: &Transaction<'_>,
    zone: &ZoneRow,
    registered: Option<i64>,
    expires: Option<i64>,
    manual: bool,
) -> Result<ZoneRow> {
    let at = now();
    let row = tx
        .query_opt(
            "UPDATE dns_zones SET
               rdap_pending=FALSE,rdap_error='',
               registered_at=CASE WHEN $7 THEN $3 ELSE COALESCE($3,registered_at) END,
               expires_at=COALESCE($4,expires_at),checked_at=$5,rdap_next=$6,
               manual_dates=CASE WHEN $4 IS NULL THEN manual_dates ELSE $7 END,
               expiry_stage=CASE WHEN $4 IS NULL OR expires_at=$4 THEN expiry_stage END
             WHERE id=$1 AND name=$2 AND revision=$8 RETURNING *",
            &[
                &zone.id,
                &zone.name,
                &registered,
                &expires,
                &at,
                &(at + 86_400),
                &manual,
                &zone.revision,
            ],
        )
        .await?
        .ok_or(STALE)?;
    ZoneRow::read(&row)
}

pub async fn due(tx: &Transaction<'_>) -> Result<Vec<i64>> {
    let at = now();
    // Reserve retries for an hour. A successful lookup advances this to a day.
    tx.query(
        "WITH due AS (
           SELECT z.id FROM dns_zones z JOIN dns_accounts a ON a.id=z.account_id
           WHERE z.expiry_notify AND NOT z.manual_dates AND NOT z.rdap_pending AND a.notify AND z.rdap_next<=$1
           ORDER BY z.rdap_next,z.id LIMIT 8 FOR UPDATE OF z SKIP LOCKED
         ) UPDATE dns_zones z SET rdap_next=$2 FROM due WHERE z.id=due.id RETURNING z.id",
        &[&at, &(at + 3600)],
    )
    .await?
    .iter()
    .map(|r| Ok(r.try_get(0)?))
    .collect()
}

// Claim just the closest outstanding threshold, even after downtime. The stage,
// event and outbox entry commit together; renewal clears the stage in save_dates.
pub async fn enqueue(tx: &Transaction<'_>, at: i64) -> Result<()> {
    // These local events are complete on insertion. Freeze each fixed route
    // once per batch, using the same ordering as dispatch::route_versions.
    tx.execute(
        "WITH candidates AS (
           SELECT z.id,z.expires_at,z.expiry_stage,CASE WHEN z.expires_at<=$1::bigint+86400 THEN 1
                WHEN z.expires_at<=$1+604800 THEN 7 ELSE 30 END AS stage
           FROM dns_zones z JOIN dns_accounts a ON a.id=z.account_id
           WHERE a.notify AND z.expiry_notify AND z.expires_at>$1::bigint
             AND z.expires_at<=$1+2592000
         ), due AS (
           SELECT id,stage FROM candidates WHERE expiry_stage IS NULL OR expiry_stage>stage
           ORDER BY expires_at,id LIMIT 64
         ), changed AS (
           UPDATE dns_zones z SET expiry_stage=due.stage FROM due WHERE z.id=due.id
           RETURNING z.account_id,z.name,z.expires_at
         ), events AS (
           INSERT INTO dns_changes(account_id,account,provider,zone,action,status,total,details,record_names,expires_at)
           SELECT a.id,a.name,a.provider,z.name,'expiry','success',0,'[]','',z.expires_at
           FROM changed z JOIN dns_accounts a ON a.id=z.account_id
           RETURNING id,account_id
         ), targets AS (
           SELECT e.id,a.channel_id FROM events e JOIN dns_accounts a ON a.id=e.account_id
         ), routes AS (
           SELECT t.channel_id,string_agg(c.id::text || ':' || c.revision::text, ',' ORDER BY c.id) AS versions
           FROM (SELECT DISTINCT channel_id FROM targets WHERE channel_id IS NOT NULL) t
           JOIN channels c ON c.id=t.channel_id OR c.id IN (
             SELECT member_id FROM members WHERE owner_id=t.channel_id
           ) GROUP BY t.channel_id
         )
         INSERT INTO dns_notifications(change_id,channel_id,route_versions,status)
         SELECT t.id,t.channel_id,r.versions,'pending' FROM targets t LEFT JOIN routes r USING(channel_id)",
        &[&at],
    )
    .await?;
    Ok(())
}
