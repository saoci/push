//! DNS mutations never run here. Consume a terminal event once, using the
//! existing message queue (or a reserved synchronous batch without storage).
use super::changes::Event;
use super::*;
use crate::{Shared, dns::Record, runtime};
use std::{sync::Arc, time::Duration};
use tokio::sync::Semaphore;

// Some transports interpret markup and mentions even for plaintext input.
// Keep provider strings single-line and inert in all channels.
fn field(s: &str) -> String {
    if s == "@" {
        return s.into();
    }
    s.chars()
        .take(300)
        .map(|c| match c {
            '<' => '＜',
            '>' => '＞',
            '&' => '＆',
            '@' => '＠',
            '[' => '［',
            ']' => '］',
            '|' => '｜',
            '`' => '｀',
            '\\' => '＼',
            c if c.is_control()
                || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}') =>
            {
                ' '
            }
            c => c,
        })
        .collect::<String>()
        .replace("://", "：//")
}

fn record(row: &Record) -> String {
    let mut text = format!(
        "{} {} {}，TTL {}",
        field(&row.name),
        field(&row.kind),
        field(&row.value),
        if row.ttl == 0 {
            "自动".into()
        } else {
            row.ttl.to_string()
        }
    );
    if !row.line.is_empty() {
        text.push_str(&format!("，线路 {}", field(&row.line)));
    }
    if let Some(priority) = row.priority {
        text.push_str(&format!("，优先级 {priority}"));
    }
    if let Some(weight) = row.weight {
        text.push_str(&format!("，权重 {weight}"));
    }
    text.push_str(if row.enabled {
        "，已启用"
    } else {
        "，已停用"
    });
    if row.proxied {
        text.push_str("，已代理");
    }
    if !row.remark.is_empty() {
        text.push_str("，备注已隐藏");
    }
    text
}

fn input(event: &Event) -> Input {
    if let Some(expiry) = event.expires_at {
        let zone = field(&event.zone);
        let days = (expiry - event.at + 86_399) / 86_400;
        let time = chrono::DateTime::from_timestamp(expiry, 0)
            .map(|v| v.format("%Y-%m-%d %H:%M UTC").to_string())
            .unwrap_or_default();
        return Input {
            title: format!("域名即将到期 · {zone}").chars().take(200).collect(),
            content: format!(
                "域名 {zone} 将在 {days} 天内到期，请及时核对并续费。\n到期时间：{time}\n账号：{}（{}）",
                field(&event.account),
                field(&event.provider)
            ),
            ..Input::default()
        };
    }
    let action = match event.action.as_str() {
        "create" => "新增解析",
        "update" => "修改解析",
        "delete" => "删除解析",
        "batch" => "批量变更",
        "external" => "检测到外部变更",
        "sync" => "同步",
        "verify" => "账号验证",
        _ => "变更",
    };
    let status = match event.status.as_str() {
        "success" => "成功",
        "failed" => "失败",
        "partial" => "部分完成",
        _ => "结果未知",
    };
    let name = field(&event.account);
    let zone = field(&event.zone);
    let subject = if zone.is_empty() { &name } else { &zone };
    let title = format!("DNS {action} · {status} · {subject}");
    let time = chrono::DateTime::from_timestamp(event.at, 0)
        .map(|at| at.format("%Y-%m-%d %H:%M:%S UTC").to_string())
        .unwrap_or_default();
    let mut content = format!(
        "DNS {action} · {status}\n账号：{name}（{}）\n时间：{time}",
        field(&event.provider)
    );
    if !zone.is_empty() {
        content.push_str(&format!("\n域名：{zone}"));
    }
    if event.total > 0 {
        content.push_str(&format!("\n已完成：{} / {}", event.completed, event.total));
    }
    if !event.error.is_empty() {
        content.push_str(&format!("\n原因：{}", field(&event.error)));
    }
    let mut shown = 0;
    let mut count = content.chars().count();
    for (index, detail) in event.details.iter().enumerate() {
        let prefix = if index < event.completed as usize || event.status == "success" {
            ""
        } else {
            "计划"
        };
        let change = match (&detail.before, &detail.after) {
            (None, Some(new)) => format!("新增 {}", record(new)),
            (Some(old), None) => format!("删除 {}", record(old)),
            (Some(old), Some(new)) => format!("修改 {}\n   → {}", record(old), record(new)),
            (None, None) => continue,
        };
        let line = format!("\n{}. {prefix}{change}", index + 1);
        count += line.chars().count();
        if count > 11900 {
            break;
        }
        content.push_str(&line);
        shown += 1;
    }
    if !event.details.is_empty() && event.total > shown {
        content.push_str(&format!("\n另有 {} 条未展示。", event.total - shown));
    }
    Input {
        title: title.chars().take(200).collect(),
        content,
        ..Input::default()
    }
}

pub(super) async fn reserve(
    db: &Transaction<'_>,
    capacity: Arc<Semaphore>,
) -> Result<Option<(i64, Option<dispatch::Batch>)>> {
    // Finish one account's previous batch before issuing its next one. Other
    // accounts can continue even when that route is slow.
    let Some(row) = db
        .query_opt(
            "WITH active AS (
             SELECT change_id FROM dns_notifications WHERE status IN ('waiting','sending')
             UNION ALL
             SELECT p.change_id FROM messages m JOIN dns_notifications p ON p.batch=m.batch
             WHERE m.status='pending' AND p.status='queued'
         )
         SELECT c.*,n.channel_id,n.route_versions
         FROM dns_notifications n JOIN dns_changes c ON c.id=n.change_id
         WHERE n.status='pending' AND c.status<>'pending' AND NOT EXISTS (
            SELECT FROM active p JOIN dns_changes prior ON prior.id=p.change_id
            WHERE prior.account_id=c.account_id AND prior.id<c.id
         ) ORDER BY n.change_id LIMIT 1 FOR UPDATE OF n",
            &[],
        )
        .await?
    else {
        return Ok(None);
    };
    let event = Event::read(&row)?;
    let id = event.id;
    let mut cfg = settings::read_settings(db).await?;
    // DNS operational details should not acquire a public sharing link.
    cfg.share = false;
    let reserved = dispatch::reserve_notification(
        db,
        row.try_get("channel_id")?,
        row.try_get("route_versions")?,
        &cfg,
        input(&event),
        capacity,
    )
    .await;
    let batch = match reserved {
        Ok(batch) => {
            let status = if cfg.persist { "queued" } else { "sending" };
            let uuid = cfg.persist.then_some(&batch.uuid);
            db.execute(
                "UPDATE dns_notifications SET batch=$1,status=$2,route_versions=NULL
                 WHERE change_id=$3",
                &[&uuid, &status, &id],
            )
            .await?;
            (!cfg.persist).then_some(batch)
        }
        Err(e) if e.0 == StatusCode::TOO_MANY_REQUESTS => return Ok(None),
        Err(e)
            if matches!(
                e.0,
                StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND | StatusCode::FORBIDDEN
            ) =>
        {
            db.execute(
                "UPDATE dns_notifications SET status='failed',error=$1,route_versions=NULL
                 WHERE change_id=$2",
                &[&e.1, &id],
            )
            .await?;
            None
        }
        Err(e) => return Err(e),
    };
    Ok(Some((id, batch)))
}

async fn notify(app: &Shared) -> Result<bool> {
    // Readers do not take the global writer lock while the outbox is idle.
    let ready = app
        .db
        .read(async |db| {
            Ok(db
                .query_opt(
                    "SELECT 1 FROM dns_notifications WHERE status='pending' LIMIT 1",
                    &[],
                )
                .await?
                .is_some())
        })
        .await?;
    if !ready {
        return Ok(false);
    }
    let capacity = app.capacity.clone();
    let Some((id, batch)) = app
        .db
        .run(async move |db| reserve(db, capacity).await)
        .await?
    else {
        return Ok(false);
    };
    if let Some(batch) = batch {
        let _permits = batch.permits;
        let results = futures_util::future::join_all(
            batch.jobs.into_iter().map(|job| runtime::execute(app, job)),
        )
        .await;
        let status = if results.iter().any(|r| match r {
            Err(_) => true,
            Ok(m) => m.failure_kind.as_deref() == Some("unknown"),
        }) {
            "unknown"
        } else if results
            .iter()
            .all(|r| matches!(r, Ok(m) if m.status == "success"))
        {
            "success"
        } else {
            "failed"
        };
        app.db
            .run(async move |db| {
                db.execute(
                "UPDATE dns_notifications SET status=$1 WHERE change_id=$2 AND status='sending'",
                &[&status, &id],
            ).await?;
                Ok(())
            })
            .await?;
    } else {
        app.runtime.wake.notify_waiters();
        app.runtime.changed();
    }
    Ok(true)
}

pub fn start_worker(app: &Shared) {
    let weak = Arc::downgrade(app);
    let mut stop = app.runtime.stop.subscribe();
    tokio::spawn(async move {
        while !*stop.borrow() {
            let Some(app) = weak.upgrade() else { break };
            match notify(&app).await {
                Ok(true) => continue,
                Err(_) => eprintln!("无法处理 DNS 变更通知"),
                Ok(false) => (),
            }
            drop(app);
            tokio::select! {
                _ = stop.changed() => break,
                _ = tokio::time::sleep(Duration::from_secs(2)) => (),
            }
        }
    });
}
