use super::*;
use crate::dns::{Record, records::redacted};
use serde_json::Value;

const FINAL: &[&str] = &["success", "failed", "unknown", "partial"];

#[derive(Clone, Serialize, Deserialize)]
pub struct Detail {
    pub before: Option<Record>,
    pub after: Option<Record>,
}

#[derive(Serialize)]
pub(super) struct Event {
    pub id: i64,
    pub account_id: i64,
    pub account: String,
    pub provider: String,
    pub zone: String,
    pub action: String,
    pub at: i64,
    pub expires_at: Option<i64>,
    pub total: i64,
    pub completed: i64,
    pub status: String,
    pub error: String,
    pub details: Vec<Detail>,
}

impl Event {
    pub(super) fn read(row: &Row) -> Result<Self> {
        Ok(Self {
            id: row.try_get("id")?,
            account_id: row.try_get("account_id")?,
            account: row.try_get("account")?,
            provider: row.try_get("provider")?,
            zone: row.try_get("zone")?,
            action: row.try_get("action")?,
            at: row.try_get("at")?,
            expires_at: row.try_get("expires_at")?,
            total: row.try_get("total")?,
            completed: row.try_get("completed")?,
            status: row.try_get("status")?,
            error: row.try_get("error")?,
            details: serde_json::from_str(row.try_get("details")?)
                .map_err(|_| internal("无法读取 DNS 变更明细"))?,
        })
    }
}

pub async fn start(
    db: &Transaction<'_>,
    a: &Account,
    zone: &str,
    action: &str,
    details: &[Detail],
    total: usize,
) -> Result<i64> {
    // Apply the audit policy here as well, before serializing or indexing.
    // In particular opaque IDs can be derived from TXT values.
    let details: Vec<_> = details
        .iter()
        .map(|detail| Detail {
            before: detail.before.as_ref().map(redacted),
            after: detail.after.as_ref().map(redacted),
        })
        .collect();
    let mut record_names = String::new();
    for detail in &details {
        for record in detail.before.iter().chain(detail.after.iter()) {
            record_names.push_str(&record.name);
            record_names.push('\n');
        }
    }
    let body = serde_json::to_string(&details).map_err(|_| internal("无法保存 DNS 变更明细"))?;
    let id: i64 = db.query_one(
        "INSERT INTO dns_changes(account_id,account,provider,zone,action,total,details,record_names)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8) RETURNING id",
        &[&a.id, &a.name, &a.provider, &zone, &action, &(total as i64), &body, &record_names],
    ).await?.try_get(0)?;
    if a.notify && action != "account" {
        let versions = dispatch::route_versions(db, a.channel_id).await?;
        db.execute(
            "INSERT INTO dns_notifications(change_id,channel_id,route_versions) VALUES($1,$2,$3)",
            &[&id, &a.channel_id, &versions],
        )
        .await?;
    }
    Ok(id)
}

pub async fn progress(db: &Transaction<'_>, id: i64, completed: usize) -> Result<()> {
    let updated = db
        .execute(
            "UPDATE dns_changes SET completed=$2
         WHERE id=$1 AND status='pending' AND completed<$2 AND total>$2",
            &[&id, &(completed as i64)],
        )
        .await?;
    if updated != 1 {
        return Err(Error(
            StatusCode::CONFLICT,
            "DNS 变更状态已更新，请核对实际结果",
        ));
    }
    Ok(())
}

pub async fn pending(db: &Transaction<'_>) -> Result<Vec<(i64, i64)>> {
    db.query(
        "SELECT id,account_id FROM dns_changes WHERE status='pending' ORDER BY id LIMIT 64",
        &[],
    )
    .await?
    .iter()
    .map(|r| Ok((r.try_get(0)?, r.try_get(1)?)))
    .collect()
}

/// Call only under the account lock. A failed COMMIT can have an ambiguous
/// outcome. Never change an already terminal result or requeue its notice.
pub async fn interrupt(db: &Transaction<'_>, id: i64, completed: usize) -> Result<()> {
    db.execute(
        "WITH stopped AS (
            UPDATE dns_changes SET status='unknown',completed=GREATEST(completed,$2),
                error='未能完整保存变更结果，请核对服务商记录'
            WHERE id=$1 AND status='pending' RETURNING id
        )
        UPDATE dns_notifications SET status='pending'
        WHERE change_id IN (SELECT id FROM stopped) AND status='waiting'",
        &[&id, &(completed as i64)],
    )
    .await?;
    Ok(())
}

pub async fn finish(
    db: &Transaction<'_>,
    id: i64,
    status: &str,
    completed: usize,
    error: &str,
) -> Result<()> {
    if !FINAL.contains(&status) {
        return Err(invalid("无效的 DNS 变更状态"));
    }
    if db
        .execute(
            "UPDATE dns_changes SET status=$2,completed=$3,error=$4
             WHERE id=$1 AND status='pending' AND total>=$3",
            &[&id, &status, &(completed as i64), &public_error(error)],
        )
        .await?
        == 0
    {
        return Err(Error(StatusCode::CONFLICT, "DNS 变更已结束或完成数量无效"));
    }
    db.execute(
        "UPDATE dns_notifications SET status='pending' WHERE change_id=$1 AND status='waiting'",
        &[&id],
    )
    .await?;
    Ok(())
}

#[derive(Clone, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Filter {
    pub page: u32,
    pub limit: u32,
    pub q: String,
    pub account_id: Option<i64>,
    pub status: String,
}

const SEARCH: &str = "FROM dns_changes
 WHERE ($1::bigint IS NULL OR account_id=$1) AND ($2='' OR status=$2)
 AND ($3='' OR strpos(lower(account),lower($3))>0 OR strpos(lower(zone),lower($3))>0
      OR strpos(lower(record_names),lower($3))>0)";

pub async fn history(db: &Transaction<'_>, filter: &Filter) -> Result<Value> {
    if filter.q.len() > 1024
        || filter.q.contains('\0')
        || (!matches!(filter.status.as_str(), "" | "pending")
            && !FINAL.contains(&filter.status.as_str()))
    {
        return Err(invalid("请检查 DNS 变更筛选条件"));
    }
    let limit = if filter.limit == 0 {
        20
    } else {
        i64::from(filter.limit.min(100))
    };
    let offset = i64::from(filter.page.saturating_sub(1)) * limit;
    let args: &[&(dyn tokio_postgres::types::ToSql + Sync)] = &[
        &filter.account_id,
        &filter.status,
        &filter.q,
        &limit,
        &offset,
    ];
    let total: i64 = db
        .query_one(&format!("SELECT count(*) {SEARCH}"), &args[..3])
        .await?
        .try_get(0)?;
    // Resolve only batches on this page. Deleted group members still count
    // towards the outcome while any message in the batch remains.
    let sql = format!(
        "SELECT c.*,n.batch,n.error AS notify_error,
          CASE WHEN n.status IS NULL THEN 'off'
               WHEN n.status='waiting' THEN 'pending'
               WHEN n.status<>'queued' THEN n.status
               WHEN delivery.sending THEN 'sending'
               WHEN delivery.queued THEN 'queued'
               WHEN delivery.uncertain THEN 'unknown'
               WHEN delivery.failed OR EXISTS(SELECT FROM removed_results r WHERE r.batch=n.batch AND r.failed>0) THEN 'failed'
               WHEN delivery.total>0 THEN 'success' ELSE 'unknown' END AS notification
         FROM (SELECT * {SEARCH} ORDER BY id DESC LIMIT $4 OFFSET $5) c
         LEFT JOIN dns_notifications n ON n.change_id=c.id
         LEFT JOIN LATERAL (
             SELECT count(*) AS total,bool_or(m.queued) AS queued,
                    bool_or(m.status='pending' AND NOT m.queued) AS sending,
                    bool_or(m.failure_kind='unknown') AS uncertain,
                    bool_or(m.status='failed') AS failed
             FROM messages m WHERE n.status='queued' AND m.batch=n.batch
         ) delivery ON TRUE ORDER BY c.id DESC"
    );
    let rows = db.query(&sql, args).await?;
    let mut items = Vec::with_capacity(rows.len());
    for row in &rows {
        let mut data = serde_json::to_value(Event::read(row)?)
            .map_err(|_| internal("无法读取 DNS 变更明细"))?;
        let notification: &str = row.try_get("notification")?;
        let notice: Option<&str> = row.try_get("notify_error")?;
        data["notification"] = notification.into();
        data["notify_error"] = notice
            .filter(|s| !s.is_empty())
            .unwrap_or(match notification {
                "unknown" => "无法确认通知投递结果，请核对通道记录",
                "failed" => "通知投递失败，请检查通道及消息记录",
                _ => "",
            })
            .into();
        data["batch"] = row.try_get::<_, Option<String>>("batch")?.into();
        items.push(data);
    }
    Ok(serde_json::json!({"total":total,"items":items}))
}
