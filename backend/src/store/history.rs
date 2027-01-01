use super::*;
use sql::{params_from_iter, types::Value};
use std::collections::BTreeMap;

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

impl Filter {
    // Generate SQL only from constant clauses. Parameterizing the actual
    // values keeps substring matches literal and date/channel indexes usable.
    fn conditions(&self) -> Result<(String, Vec<Value>)> {
        if self.from.zip(self.until).is_some_and(|(a, b)| a >= b)
            || self.channel_id.is_some_and(|id| id < 1)
            || self.batch.len() > 64
            || self.q.len() > 4096
            || self.recipient.len() > 1024
            || self.error.len() > 1024
        {
            return Err(invalid("请检查筛选条件和日期范围"));
        }
        let mut parts = vec!["1"];
        let mut values = Vec::new();
        if !self.q.is_empty() {
            parts.push(
                "(instr(title,?1)>0 OR instr(content,?1)>0 OR instr(channel,?1)>0
                OR instr(description,?1)>0 OR batch=?1 OR CAST(id AS TEXT)=?1)",
            );
            values.push(Value::Text(self.q.clone()));
        }
        match self.status.as_str() {
            "" => (),
            "queued" => parts.push("queued=1"),
            "pending" | "success" | "failed" => {
                parts.push("(queued=0 AND status=?)");
                values.push(Value::Text(self.status.clone()));
            }
            "partial" | "unknown" | "rejected" => {
                parts.push("failure_kind=?");
                values.push(Value::Text(self.status.clone()));
            }
            _ => return Err(invalid("无效的消息状态")),
        }
        if let Some(id) = self.channel_id {
            parts.push("(channel_id=? OR owner_id=?)");
            values.extend([Value::Integer(id), Value::Integer(id)]);
        }
        for (part, bound) in [("created_at>=?", self.from), ("created_at<?", self.until)] {
            if let Some(value) = bound {
                parts.push(part);
                values.push(Value::Integer(value));
            }
        }
        for (part, field) in [
            ("batch=?", &self.batch),
            ("instr(recipient,?)>0", &self.recipient),
            ("instr(error,?)>0", &self.error),
        ] {
            if !field.is_empty() {
                parts.push(part);
                values.push(Value::Text(field.clone()));
            }
        }
        if self.grouped {
            parts.push("batch!=''");
        }
        Ok((
            format!("FROM messages WHERE {}", parts.join(" AND ")),
            values,
        ))
    }
}

fn batch_totals(db: &sql::Connection, uuid: &str) -> Result<Totals> {
    let mut stmt = db.prepare_cached(
        "SELECT count(*), count(*) FILTER (WHERE status='success'), count(*) FILTER (WHERE status='failed'),
        (SELECT coalesce(sum(total),0) FROM removed_results WHERE batch=?1),
        (SELECT coalesce(sum(failed),0) FROM removed_results WHERE batch=?1)
        FROM messages WHERE batch=?1"
    )?;
    Ok(stmt.query_row([uuid], |r| {
        let removed: i64 = r.get(3)?;
        let removed_failed: i64 = r.get(4)?;
        Ok(Totals {
            total: r.get::<_, i64>(0)? + removed,
            success: r.get::<_, i64>(1)? + removed - removed_failed,
            failed: r.get::<_, i64>(2)? + removed_failed,
            removed,
        })
    })?)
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
        let (cond, mut values) = filter.conditions()?;
        self.run(move |db| {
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
            let total = db.query_row(
                &format!("SELECT {count} {cond}"),
                params_from_iter(&values),
                |r| r.get(0),
            )?;
            let sql = if filter.grouped {
                format!(
                    "SELECT * FROM messages WHERE id IN (
                    SELECT max(id) {cond} GROUP BY batch ORDER BY max(id) DESC LIMIT ? OFFSET ?
                ) ORDER BY id DESC"
                )
            } else {
                format!("SELECT * {cond} ORDER BY id DESC LIMIT ? OFFSET ?")
            };
            values.extend([Value::Integer(i64::from(limit)), Value::Integer(offset)]);
            let mut items = db
                .prepare(&sql)?
                .query_map(params_from_iter(values), message)?
                .collect::<sql::Result<Vec<_>>>()?;
            let cfg = settings::read_settings(db)?;
            let mut batches = BTreeMap::new();
            for item in &mut items {
                attach_share(item, &cfg);
                // A filter chooses matching batches, never a misleading subset of their outcomes.
                if filter.grouped {
                    batches.insert(item.uuid.clone(), batch_totals(db, &item.uuid)?);
                }
            }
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
        self.run(move |db| {
            let channels = db
                .prepare(
                    "WITH metrics AS (
                   SELECT channel_id, max(id) AS latest, count(*) AS total,
                     count(*) FILTER(WHERE status='success') AS success,
                     count(*) FILTER(WHERE status='failed') AS failed,
                     avg(duration_ms) AS duration, count(duration_ms) AS timed
                   FROM messages WHERE created_at>=? AND created_at<? GROUP BY channel_id
                 )
                 SELECT m.channel_id,m.channel,m.kind,total,success,failed,duration,timed
                 FROM metrics JOIN messages m ON m.id=latest ORDER BY total DESC,m.channel_id",
                )?
                .query_map([from, until], |r| {
                    Ok(ChannelStats {
                        channel_id: r.get(0)?,
                        channel: r.get(1)?,
                        kind: r.get(2)?,
                        counts: Counts {
                            total: r.get(3)?,
                            success: r.get(4)?,
                            failed: r.get(5)?,
                        },
                        average_ms: r.get(6)?,
                        timed: r.get(7)?,
                    })
                })?
                .collect::<sql::Result<_>>()?;
            let failures=db.prepare(
                "SELECT coalesce(failure_kind,'unknown'),coalesce(error,'原因未知'),count(*) AS n
                 FROM messages WHERE created_at>=? AND created_at<? AND status='failed'
                 GROUP BY failure_kind,error ORDER BY n DESC,1,2 LIMIT 10"
            )?.query_map([from,until],|r| Ok(Cause {
                failure_kind:r.get(0)?,error:r.get(1)?,count:r.get(2)?
            }))?.collect::<sql::Result<_>>()?;
            Ok(Breakdown { channels, failures })
        })
        .await
    }
}
