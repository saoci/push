use super::*;

pub(super) async fn sample(
    db: &Transaction<'_>,
    id: i64,
    at: i64,
    ok: bool,
    ms: Option<i64>,
    reason: Option<&str>,
) -> Result<()> {
    db.execute(
        "WITH sample AS (
            INSERT INTO monitor_checks(monitor_id,at,ok,ms,reason)
            VALUES($1,$2,$3,$4,$5) RETURNING monitor_id,at,ok
         )
         INSERT INTO monitor_stats AS s(monitor_id,period,start,total,successes)
         SELECT monitor_id,period,at/period*period,1,ok::integer
         FROM sample CROSS JOIN (VALUES(3600::bigint),(86400::bigint)) periods(period)
         ON CONFLICT(monitor_id,period,start) DO UPDATE SET
         total=s.total+1,successes=s.successes+excluded.successes",
        &[&id, &at, &ok, &ms, &reason],
    )
    .await?;
    Ok(())
}

pub async fn prune(db: &Transaction<'_>) -> Result<()> {
    let at = now();
    db.execute("DELETE FROM monitor_checks WHERE at<$1", &[&(at - 7 * DAY)])
        .await?;
    db.execute(
        "DELETE FROM monitor_stats WHERE (period=3600 AND start<$1) OR (period=86400 AND start<$2)",
        &[&(at - 90 * DAY), &(at - 365 * DAY)],
    )
    .await?;
    Ok(())
}

// The 24-hour and 7-day windows include raw checks from the partial first
// hour. Only the 30-day window extends beyond raw retention.
async fn counts(db: &Transaction<'_>, id: i64, at: i64, days: i64) -> Result<(i64, i64)> {
    let from = at - days * DAY;
    let hour = if days > 7 {
        from / 3600 * 3600
    } else {
        (from + 3599) / 3600 * 3600
    };
    let r = db.query_one(
        "SELECT coalesce(sum(successes),0)::bigint, coalesce(sum(total),0)::bigint FROM (
            SELECT successes,total FROM monitor_stats WHERE monitor_id=$1 AND period=3600 AND start>=$2
            UNION ALL SELECT ok::integer,1 FROM monitor_checks WHERE monitor_id=$1 AND at>=$3 AND at<$2
         ) samples",
        &[&id,&hour,&from],
    ).await?;
    Ok((r.try_get(0)?, r.try_get(1)?))
}

fn json_column(row: &Row, name: &str) -> Result<Value> {
    serde_json::from_str(row.try_get(name)?).map_err(|_| internal("无法读取监控统计"))
}

// Read the selected page (or the admin list) in a single round trip. Only
// the admin path looks up memberships in other pages.
pub(super) async fn summaries(
    db: &Transaction<'_>,
    at: i64,
    monitor: Option<i64>,
    page: Option<i64>,
) -> Result<Vec<Value>> {
    let from = at - DAY;
    let first_hour = (from + 3599) / 3600 * 3600;
    let rows = db.query(
        "SELECT m.id,m.config,m.state,m.next_at,m.revision,m.busy_until,s.name,s.group_name,
            (SELECT coalesce(json_agg(json_build_array(start,successes,total) ORDER BY start),'[]')::text
               FROM monitor_stats WHERE monitor_id=m.id AND period=86400 AND start>=$3) AS days,
            (SELECT json_build_array(coalesce(sum(successes),0),coalesce(sum(total),0))::text FROM (
                SELECT successes,total FROM monitor_stats WHERE monitor_id=m.id AND period=3600 AND start>=$4
                UNION ALL SELECT ok::integer,1 FROM monitor_checks WHERE monitor_id=m.id AND at>=$5 AND at<$4
             ) samples) AS day,
            CASE WHEN $2::bigint IS NULL THEN (
                SELECT coalesce(json_agg(json_build_object('slug',p.slug,'title',p.title,
                    'published',p.published,'name',l.name) ORDER BY p.id),'[]')::text
                FROM status_page_services l JOIN status_pages p ON p.id=l.page_id WHERE l.monitor_id=m.id
            ) END AS links
         FROM monitors m LEFT JOIN status_page_services s ON s.monitor_id=m.id AND s.page_id=$2
         WHERE ($1::bigint IS NULL OR m.id=$1) AND ($2::bigint IS NULL OR s.monitor_id IS NOT NULL)
         ORDER BY s.position,m.id",
        &[&monitor,&page,&(at / DAY * DAY - 89 * DAY), &first_hour,&from],
    ).await?;
    rows.iter()
        .map(|r| {
            let m = read_monitor(r)?;
            // Always construct the public response from an explicit allowlist.
            let mut value = if page.is_some() {
                let name: &str = r.try_get("name")?;
                let group: &str = r.try_get("group_name")?;
                let mut public = json!({"name":name,"kind":m.config.kind,"status":m.state.status});
                if !group.is_empty() {
                    public["group"] = json!(group);
                }
                public
            } else {
                let links = json_column(r, "links")?;
                let alias = links
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|p| p["slug"] == "")
                    .and_then(|page| page["name"].as_str())
                    .unwrap_or_default();
                let mut admin = json!(m);
                admin["config"]["public_name"] = json!(alias);
                admin["config"]["revision"] = json!(m.config_revision(alias)?);
                admin["status_pages"] = links;
                admin
            };
            value["days"] = json_column(r, "days")?;
            value["day"] = json_column(r, "day")?;
            Ok(value)
        })
        .collect()
}

pub async fn list(db: &Transaction<'_>) -> Result<Vec<Value>> {
    summaries(db, now(), None, None).await
}

pub async fn detail(db: &Transaction<'_>, id: i64) -> Result<Value> {
    let at = now();
    let mut value = summaries(db, at, Some(id), None)
        .await?
        .pop()
        .ok_or(MISSING_MONITOR)?;
    let args: &[&(dyn tokio_postgres::types::ToSql + Sync)] = &[&id];
    let checks = db.query(
        "SELECT at,ok,ms,reason FROM monitor_checks WHERE monitor_id=$1
         ORDER BY at DESC,id DESC LIMIT 240",
        args,
    );
    let incidents = db.query(
        "SELECT started,reason,ended,resolution FROM monitor_incidents
         WHERE monitor_id=$1 ORDER BY id DESC LIMIT 100",
        args,
    );
    let alerts = db.query(
        "SELECT kind,at,batch,error,CASE WHEN status!='queued' THEN status
         WHEN EXISTS(SELECT 1 FROM messages m WHERE m.batch=a.batch AND m.status='pending') THEN 'queued'
         WHEN EXISTS(SELECT 1 FROM messages m WHERE m.batch=a.batch AND m.status='failed') THEN 'failed'
         WHEN EXISTS(SELECT 1 FROM removed_results r WHERE r.batch=a.batch AND r.failed>0) THEN 'failed'
         WHEN EXISTS(SELECT 1 FROM messages m WHERE m.batch=a.batch) THEN 'success'
         ELSE 'unknown' END FROM monitor_alerts a WHERE monitor_id=$1 ORDER BY id DESC LIMIT 100",
        args,
    );
    let (week, month, checks, incidents, alerts) = tokio::join!(
        counts(db, id, at, 7),
        counts(db, id, at, 30),
        checks,
        incidents,
        alerts
    );
    value["week"] = json!(week?);
    value["month"] = json!(month?);
    value["checks"] = Value::Array(
        checks?
            .iter()
            .rev()
            .map(|r| {
                Ok(json!({
                    "at": r.try_get::<_, i64>(0)?,
                    "ok": r.try_get::<_, bool>(1)?,
                    "ms": r.try_get::<_, Option<i64>>(2)?,
                    "reason": r.try_get::<_, Option<String>>(3)?,
                }))
            })
            .collect::<Result<_>>()?,
    );
    value["incidents"] = Value::Array(
        incidents?
            .iter()
            .map(|r| {
                Ok(json!({
                    "started": r.try_get::<_, i64>(0)?,
                    "reason": r.try_get::<_, String>(1)?,
                    "ended": r.try_get::<_, Option<i64>>(2)?,
                    "resolution": r.try_get::<_, Option<String>>(3)?,
                }))
            })
            .collect::<Result<_>>()?,
    );
    value["alerts"] = Value::Array(
        alerts?
            .iter()
            .map(|r| {
                Ok(json!({
                    "kind": r.try_get::<_, String>(0)?,
                    "at": r.try_get::<_, i64>(1)?,
                    "batch": r.try_get::<_, Option<String>>(2)?,
                    "error": r.try_get::<_, Option<String>>(3)?,
                    "status": r.try_get::<_, String>(4)?,
                }))
            })
            .collect::<Result<_>>()?,
    );
    Ok(value)
}

// Aggregate all monitors at once. For fractional-hour time zones, count the
// partial hour at each boundary from raw checks while they are still retained.
async fn trend(db: &Transaction<'_>, edges: &[i64]) -> Result<Vec<(i64, i64)>> {
    let rows = db
        .query(
            "WITH boundaries AS (
            SELECT idx, edge / 3600 * 3600 AS hour,
                   count(*) FILTER (WHERE c.ok) AS ok, count(c.at) AS n
            FROM unnest($1::bigint[]) WITH ORDINALITY AS d(edge,idx)
            LEFT JOIN monitor_checks c ON edge / 3600 * 3600 >= $2 AND edge % 3600 <> 0
                AND c.at >= edge / 3600 * 3600 AND c.at < edge
            GROUP BY idx, edge
         )
         SELECT (coalesce(sum(s.successes),0) + hi.ok - lo.ok)::bigint,
                (coalesce(sum(s.total),0) + hi.n - lo.n)::bigint
         FROM boundaries lo JOIN boundaries hi ON hi.idx = lo.idx + 1
         LEFT JOIN monitor_stats s ON s.period=3600 AND s.start>=lo.hour AND s.start<hi.hour
         GROUP BY lo.idx, lo.ok, lo.n, hi.ok, hi.n ORDER BY lo.idx",
            &[&edges, &(now() - 7 * DAY)],
        )
        .await?;
    rows.iter()
        .map(|row| Ok((row.try_get(0)?, row.try_get(1)?)))
        .collect()
}

pub async fn overview(db: &Transaction<'_>, edges: Option<&[i64]>) -> Result<Value> {
    let mut counts = json!({"up":0,"down":0,"paused":0,"unknown":0,"maintenance":0});
    for row in db
        .query(
            "SELECT state::jsonb->>'status', count(*) FROM monitors GROUP BY 1",
            &[],
        )
        .await?
    {
        let status: &str = row.try_get(0)?;
        counts[status] = json!(row.try_get::<_, i64>(1)?);
    }
    if let Some(edges) = edges {
        counts["days"] = json!(trend(db, edges).await?);
    }
    Ok(counts)
}
