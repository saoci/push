use super::*;
use std::collections::BTreeMap;
use tokio_postgres::types::ToSql;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Filter {
    pub status: String,
    pub q: String,
    pub channel_id: Option<i64>,
    pub from: Option<i64>,
    pub until: Option<i64>,
    pub batch: String,
    pub recipient: String,
    pub error: String,
    pub grouped: bool,
    pub page: u32,
    pub limit: u32,
}

#[derive(Serialize)]
pub struct History {
    pub total: i64,
    pub items: Vec<Message>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub batches: BTreeMap<String, Totals>,
}

#[derive(Serialize)]
pub struct Totals {
    pub total: i64,
    pub success: i64,
    pub failed: i64,
    pub removed: i64,
}

type Params<'a> = Vec<&'a (dyn ToSql + Sync)>;

impl Filter {
    // Generate SQL only from constant clauses. Parameterizing the actual
    // values keeps substring matches literal and date/channel indexes usable.
    fn conditions(&self) -> Result<(String, Params<'_>)> {
        if self.from.zip(self.until).is_some_and(|(a, b)| a >= b)
            || self.channel_id.is_some_and(|id| id < 1)
            || self.batch.len() > 64
            || self.q.len() > 4096
            || self.recipient.len() > 1024
            || self.error.len() > 1024
            || [&self.q, &self.batch, &self.recipient, &self.error]
                .iter()
                .any(|value| value.contains('\0'))
        {
            return Err(invalid("请检查筛选条件和日期范围"));
        }
        let mut parts = vec!["TRUE".to_owned()];
        let mut values: Params = Vec::new();
        if !self.q.is_empty() {
            parts.push(
                "(strpos(title,$1)>0 OR strpos(content,$1)>0 OR strpos(channel,$1)>0
                OR strpos(description,$1)>0 OR batch=$1 OR id::text=$1)"
                    .to_owned(),
            );
            values.push(&self.q);
        }
        match self.status.as_str() {
            "" => (),
            "queued" => parts.push("queued".to_owned()),
            "pending" | "success" | "failed" => {
                values.push(&self.status);
                parts.push(format!("(NOT queued AND status=${})", values.len()));
            }
            "partial" | "unknown" | "rejected" => {
                values.push(&self.status);
                parts.push(format!("failure_kind=${}", values.len()));
            }
            _ => return Err(invalid("无效的消息状态")),
        }
        if let Some(id) = &self.channel_id {
            values.push(id);
            let n = values.len();
            parts.push(format!("(channel_id=${n} OR owner_id=${n})"));
        }
        for (part, bound) in [("created_at>=", &self.from), ("created_at<", &self.until)] {
            if let Some(value) = bound {
                values.push(value);
                parts.push(format!("{part}${}", values.len()));
            }
        }
        if !self.batch.is_empty() {
            values.push(&self.batch);
            parts.push(format!("batch=${}", values.len()));
        }
        for (column, field) in [("recipient", &self.recipient), ("error", &self.error)] {
            if !field.is_empty() {
                values.push(field);
                parts.push(format!("strpos({column},${})>0", values.len()));
            }
        }
        if self.grouped {
            parts.push("batch!=''".to_owned());
        }
        Ok((
            format!("FROM messages WHERE {}", parts.join(" AND ")),
            values,
        ))
    }
}

// A filter selects batches. Retrieve all their outcomes, including partial
// deletions, in a single query regardless of page size.
async fn batch_totals(db: &Transaction<'_>, items: &[Message]) -> Result<BTreeMap<String, Totals>> {
    let ids: Vec<_> = items.iter().map(|m| m.uuid.as_str()).collect();
    let rows = db
        .query(
            "SELECT batch,count(*),count(*) FILTER(WHERE status='success'),
                count(*) FILTER(WHERE status='failed'),
                (SELECT coalesce(sum(total),0)::bigint FROM removed_results r WHERE r.batch=m.batch),
                (SELECT coalesce(sum(failed),0)::bigint FROM removed_results r WHERE r.batch=m.batch)
             FROM messages m WHERE batch=ANY($1) GROUP BY batch",
            &[&ids],
        )
        .await?;
    rows.iter()
        .map(|r| {
            let removed: i64 = r.try_get(4)?;
            let removed_failed: i64 = r.try_get(5)?;
            Ok((
                r.try_get(0)?,
                Totals {
                    total: r.try_get::<_, i64>(1)? + removed,
                    success: r.try_get::<_, i64>(2)? + removed - removed_failed,
                    failed: r.try_get::<_, i64>(3)? + removed_failed,
                    removed,
                },
            ))
        })
        .collect()
}

#[derive(Serialize)]
pub struct Breakdown {
    pub channels: Vec<ChannelStats>,
    pub failures: Vec<Cause>,
}

#[derive(Serialize)]
pub struct ChannelStats {
    pub channel_id: i64,
    pub channel: String,
    pub kind: String,
    #[serde(flatten)]
    pub counts: Counts,
    pub average_ms: Option<f64>,
    pub timed: i64,
}

#[derive(Serialize)]
pub struct Cause {
    pub failure_kind: String,
    pub error: String,
    pub count: i64,
}

impl Db {
    pub async fn history(&self, filter: Filter) -> Result<History> {
        self.read(async move |db| {
            let (cond, mut values) = filter.conditions()?;
            let limit = if filter.limit == 0 {
                20
            } else {
                filter.limit.min(100)
            };
            let offset = i64::from(filter.page.saturating_sub(1)) * i64::from(limit);
            let count = if filter.grouped {
                "count(DISTINCT batch)"
            } else {
                "count(*)"
            };
            let total = db
                .query_one(&format!("SELECT {count} {cond}"), &values)
                .await?
                .try_get(0)?;
            let limit = i64::from(limit);
            let page = format!("LIMIT ${} OFFSET ${}", values.len() + 1, values.len() + 2);
            let sql = if filter.grouped {
                format!(
                    "SELECT * FROM messages WHERE id IN (
                    SELECT max(id) {cond} GROUP BY batch ORDER BY max(id) DESC {page}
                ) ORDER BY id DESC"
                )
            } else {
                format!("SELECT * {cond} ORDER BY id DESC {page}")
            };
            values.push(&limit);
            values.push(&offset);
            let mut items = db
                .query(&sql, &values)
                .await?
                .iter()
                .map(message)
                .collect::<Result<Vec<_>>>()?;
            let cfg = settings::read_settings(db).await?;
            for item in &mut items {
                attach_share(item, &cfg);
            }
            let batches = if filter.grouped && !items.is_empty() {
                batch_totals(db, &items).await?
            } else {
                BTreeMap::new()
            };
            Ok(History {
                total,
                items,
                batches,
            })
        })
        .await
    }

    pub async fn breakdown(&self, from: i64, until: i64) -> Result<Breakdown> {
        if !(1..=32 * 86400).contains(&until.saturating_sub(from)) {
            return Err(invalid("请指定不超过 32 天的统计范围"));
        }
        self.read(async move |db| {
            let channels = db
                .query(
                    "WITH metrics AS (
                   SELECT channel_id, max(id) AS latest, count(*) AS total,
                     count(*) FILTER(WHERE status='success') AS success,
                     count(*) FILTER(WHERE status='failed') AS failed,
                     avg(duration_ms)::double precision AS duration, count(duration_ms) AS timed
                   FROM messages WHERE created_at>=$1 AND created_at<$2 GROUP BY channel_id
                 )
                 SELECT m.channel_id,m.channel,m.kind,total,success,failed,duration,timed
                 FROM metrics JOIN messages m ON m.id=latest ORDER BY total DESC,m.channel_id",
                    &[&from, &until],
                )
                .await?
                .iter()
                .map(|r| {
                    Ok(ChannelStats {
                        channel_id: r.try_get(0)?,
                        channel: r.try_get(1)?,
                        kind: r.try_get(2)?,
                        counts: Counts {
                            total: r.try_get(3)?,
                            success: r.try_get(4)?,
                            failed: r.try_get(5)?,
                        },
                        average_ms: r.try_get(6)?,
                        timed: r.try_get(7)?,
                    })
                })
                .collect::<Result<_>>()?;
            let failures = db
                .query(
                    "SELECT coalesce(failure_kind,'unknown'),coalesce(error,'原因未知'),count(*) AS n
                     FROM messages WHERE created_at>=$1 AND created_at<$2 AND status='failed'
                     GROUP BY failure_kind,error ORDER BY n DESC,1,2 LIMIT 10",
                    &[&from, &until],
                )
                .await?
                .iter()
                .map(|r| {
                    Ok(Cause {
                        failure_kind: r.try_get(0)?,
                        error: r.try_get(1)?,
                        count: r.try_get(2)?,
                    })
                })
                .collect::<Result<_>>()?;
            Ok(Breakdown { channels, failures })
        })
        .await
    }
}
