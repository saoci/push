use super::*;
use crate::auth::{Grant, Scope};
use std::sync::Arc;
use tokio::sync::Semaphore;

// Group edits (including recipients) bump the owner's revision. A member's
// own destination can also change independently of its group.
pub(super) async fn route_versions(
    db: &Transaction<'_>,
    channel_id: Option<i64>,
) -> Result<Option<String>> {
    let Some(id) = channel_id else {
        return Ok(None);
    };
    Ok(db
        .query_one(
            "SELECT string_agg(id::text || ':' || revision::text, ',' ORDER BY id)
         FROM channels WHERE id=$1 OR id IN (SELECT member_id FROM members WHERE owner_id=$1)",
            &[&id],
        )
        .await?
        .try_get(0)?)
}

// Queue-backed notifications and synchronous sends use the same admission,
// channel expansion and storage checks as regular messages.
pub async fn reserve_alert(
    db: &Transaction<'_>,
    capacity: Arc<Semaphore>,
) -> Result<Option<(i64, Option<dispatch::Batch>)>> {
    // Keep notifications for one monitor in order even with several delivery
    // workers. An unrelated pending batch must not delay other monitors.
    let Some(row) = db
        .query_opt(
            "SELECT id,channel_id,custom_title,custom_content,route_versions
         FROM monitor_alerts a WHERE a.status='pending' AND NOT EXISTS (
            SELECT 1 FROM monitor_alerts prior JOIN messages m ON m.batch=prior.batch
            WHERE prior.monitor_id=a.monitor_id AND prior.id<a.id
              AND prior.status='queued' AND m.status='pending'
         ) ORDER BY id LIMIT 1 FOR UPDATE",
            &[],
        )
        .await?
    else {
        return Ok(None);
    };
    let id: i64 = row.try_get("id")?;
    let channel_id: Option<i64> = row.try_get("channel_id")?;
    let versions: Option<String> = row.try_get("route_versions")?;
    let cfg = settings::read_settings(db).await?;
    let input = Input {
        title: row.try_get("custom_title")?,
        content: row.try_get("custom_content")?,
        asynchronous: cfg.persist,
        ..Default::default()
    };
    let grant = Grant {
        channel_id,
        can_status: true,
        private: false,
    };
    let result = match (channel_id, versions) {
        (Some(_), None) => Err(invalid("告警缺少通道配置版本，已取消投递")),
        (Some(_), expected) if expected != route_versions(db, channel_id).await? => {
            Err(invalid("原通道、群组或其成员已变更，已取消投递"))
        }
        _ => match input.normalize(false) {
            Ok(plan) => {
                dispatch::reserve_targets(db, &Scope::All, grant, &cfg, plan, capacity).await
            }
            Err(e) => Err(e),
        },
    };
    let batch = match result {
        Ok(batch) => {
            let status = if cfg.persist { "queued" } else { "sending" };
            db.execute("UPDATE monitor_alerts SET batch=$1,status=$2,custom_title=NULL,custom_content=NULL,
                 route_versions=NULL WHERE id=$3", &[&batch.uuid, &status, &id]).await?;
            (!cfg.persist).then_some(batch)
        }
        Err(e)
            if matches!(
                e.0,
                StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND | StatusCode::FORBIDDEN
            ) =>
        {
            // A permanent routing or message error must not block later events.
            db.execute("UPDATE monitor_alerts SET status='failed',error=$1,custom_title=NULL,custom_content=NULL,
                 route_versions=NULL WHERE id=$2", &[&e.1, &id]).await?;
            None
        }
        Err(e) if e.0 == StatusCode::TOO_MANY_REQUESTS => return Ok(None),
        Err(e) => return Err(e),
    };
    Ok(Some((id, batch)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn webhook(path: &str) -> Edit {
        Edit {
            name: "hook".into(),
            kind: "webhook".into(),
            enabled: true,
            secret: format!("http://127.0.0.1:1234/{path}"),
            ..Default::default()
        }
    }

    fn group(ids: [i64; 2]) -> Edit {
        Edit {
            name: "team".into(),
            kind: "group".into(),
            enabled: true,
            members: Some(
                ids.map(|id| channels::Member {
                    id,
                    to: String::new(),
                })
                .into(),
            ),
            ..Default::default()
        }
    }

    async fn queue_event(db: &Db, channel_id: Option<i64>) -> i64 {
        db.run(async move |db| {
            let cfg = Config {
                name: "night".into(),
                kind: Kind::Heartbeat,
                channel_id,
                ..Default::default()
            };
            let id = save(db, None, cfg, false).await?["id"].as_i64().unwrap();
            let m = get(db, id).await?;
            notification::enqueue(db, id, &m.config, &m.state, "down", 100, 100).await?;
            Ok(id)
        })
        .await
        .unwrap()
    }

    async fn admit(db: &Db) {
        db.run(async |db| {
            let (_, batch) = reserve_alert(db, Arc::new(Semaphore::new(16)))
                .await?
                .unwrap();
            assert!(batch.is_none());
            Ok(())
        })
        .await
        .unwrap();
    }

    async fn alert(db: &Db, id: i64) -> Value {
        db.read(async move |db| Ok(detail(db, id).await?["alerts"][0].clone()))
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn fixed_alerts_reject_changed_channels_members_and_groups_after_restart() {
        let db = Db::test().await;
        let hook = db.save(None, webhook("old"), true).await.unwrap().id;
        let team = db.save(None, group([1, hook]), true).await.unwrap().id;
        let direct = queue_event(&db, Some(hook)).await;
        let member_changed = queue_event(&db, Some(team)).await;
        db.save(Some(hook), webhook("new"), true).await.unwrap();
        let group_changed = queue_event(&db, Some(team)).await;
        db.save(Some(team), group([hook, 1]), true).await.unwrap();
        let current = queue_event(&db, Some(team)).await;
        let db = db.reopen().await;
        for id in [direct, member_changed, group_changed] {
            admit(&db).await;
            let rejected = alert(&db, id).await;
            assert_eq!(rejected["status"], "failed");
            assert!(rejected["error"].as_str().unwrap().contains("已变更"));
            assert!(rejected["batch"].is_null());
            assert!(db.claim().await.unwrap().is_none());
        }
        admit(&db).await;
        assert_eq!(alert(&db, current).await["status"], "queued");
        assert_eq!(db.claim().await.unwrap().unwrap().channel.id, hook);
        assert_eq!(db.claim().await.unwrap().unwrap().channel.id, 1);
    }

    #[tokio::test]
    async fn a_busy_sender_checks_the_fixed_route_again_before_synchronous_delivery() {
        let db = Db::test().await;
        let hook = db.save(None, webhook("old"), true).await.unwrap().id;
        db.set_default(hook).await.unwrap();
        let mut settings = db.settings().await.unwrap();
        settings.persist = false;
        db.configure(settings).await.unwrap();
        let id = queue_event(&db, Some(hook)).await;
        db.run(async |db| {
            assert!(
                reserve_alert(db, Arc::new(Semaphore::new(0)))
                    .await?
                    .is_none()
            );
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(alert(&db, id).await["status"], "pending");
        db.save(Some(hook), webhook("new"), true).await.unwrap();
        admit(&db).await;
        assert_eq!(alert(&db, id).await["status"], "failed");
    }

    #[tokio::test]
    async fn unversioned_fixed_alerts_fail_but_default_alerts_follow_the_current_default() {
        let db = Db::test().await;
        let hook = db.save(None, webhook("new"), true).await.unwrap().id;
        let fixed = queue_event(&db, Some(1)).await;
        let default = queue_event(&db, None).await;
        db.run(async |db| {
            // Never infer a missing route snapshot from the current channel.
            db.execute("UPDATE monitor_alerts SET route_versions=NULL", &[])
                .await?;
            Ok(())
        })
        .await
        .unwrap();
        db.set_default(hook).await.unwrap();
        admit(&db).await;
        let rejected = alert(&db, fixed).await;
        assert_eq!(rejected["status"], "failed");
        assert!(
            rejected["error"]
                .as_str()
                .unwrap()
                .contains("缺少通道配置版本")
        );
        assert!(db.claim().await.unwrap().is_none());
        admit(&db).await;
        assert_eq!(alert(&db, default).await["status"], "queued");
        assert_eq!(db.claim().await.unwrap().unwrap().channel.id, hook);
    }

    #[tokio::test]
    async fn alert_status_counts_deleted_group_results_until_the_last_message_is_gone() {
        let db = Db::test().await;
        let hook = db.save(None, webhook("original"), true).await.unwrap().id;
        let team = db.save(None, group([hook, 1]), true).await.unwrap().id;
        for failed in [true, false] {
            let id = queue_event(&db, Some(team)).await;
            admit(&db).await;
            let first = db.claim().await.unwrap().unwrap().message;
            let first_id = first.id;
            let error = failed.then(|| delivery::Failure::Rejected("failure".into()));
            db.finish(first, error).await.unwrap();
            assert_eq!(db.delete_messages(Some(first_id), 0).await.unwrap(), 1);
            assert_eq!(alert(&db, id).await["status"], "queued");

            let last = db.claim().await.unwrap().unwrap().message;
            let result = db.finish(last, None).await.unwrap();
            let batch = db.status(Scope::All, result.uuid).await.unwrap();
            assert_eq!(batch.removed_failed, i64::from(failed));
            let expected = if failed { "failed" } else { "success" };
            assert_eq!(alert(&db, id).await["status"], expected);
            assert_eq!(db.delete_messages(Some(result.id), 0).await.unwrap(), 1);
            assert_eq!(alert(&db, id).await["status"], "unknown");
        }
    }
}
