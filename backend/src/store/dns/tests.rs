use super::*;
use crate::{
    delivery::Failure,
    dns::Record,
    store::{Db, Edit, channels::Member},
};
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::Semaphore;

fn binding(id: i64) -> Account {
    Account {
        id,
        name: format!("账号{id}"),
        provider: "powerdns".into(),
        config: Credentials::from([("endpoint".into(), "https://private.example".into())]),
        secret: vec![0, 255, 0, 1],
        notify: true,
        channel_id: None,
        watch: true,
        selection: None,
        revision: 0,
        synced_at: None,
        error: String::new(),
    }
}

#[tokio::test]
async fn snapshots_are_scoped_to_account_and_remote_id_and_expire_on_rebinding() {
    let db = Db::test().await;
    db.run(async |tx| {
        assert!(first_account(tx).await?.is_none());
        let first = binding(next_account_id(tx).await?);
        let mut second = binding(next_account_id(tx).await?);
        second.watch = false;
        let mut rows = vec![
            Zone::new("id1", "same.example"),
            Zone::new("id2", "same.example"),
        ];
        let first = save(tx, &first, &rows, false).await?;
        let second = save(tx, &second, &rows[..1], false).await?;
        let sample = first_account(tx).await?.unwrap();
        assert_eq!(sample.id, first.id);
        assert_eq!(sample.secret, first.secret);
        let (accounts, zones) = index(tx).await?;
        assert_eq!((accounts.len(), zones.len()), (2, 3));
        assert!(
            accounts
                .iter()
                .all(|a| a.config.is_empty() && a.secret == [0, 255, 0, 1])
        );
        assert!(accounts[0].synced_at.is_some());
        assert!(
            serde_json::to_value(&accounts[0])
                .unwrap()
                .get("secret")
                .is_none()
        );
        assert!(
            serde_json::to_value(&zones[0])
                .unwrap()
                .get("remote_id")
                .is_none()
        );
        let id = zones[0].id;
        let sibling = zones[1].id;
        let other = zones[2].id;
        assert_eq!(due(tx, 1).await?, vec![id]);
        assert_eq!(due(tx, 5).await?, vec![sibling]);
        assert!(due(tx, 5).await?.is_empty());
        group(tx, id, 1, "生产", Some("官网"), None).await?;
        assert_eq!(
            group(tx, id, 1, "过期", None, None).await.unwrap_err().0,
            StatusCode::CONFLICT
        );
        let at = now();
        store_snapshot(tx, id, &[0, 1], 7, at).await?;
        store_snapshot(tx, sibling, &[2], 9, at).await?;
        store_snapshot(tx, other, &[3], 1, at).await?;
        assert!(account_error(tx, first.id, "权限不足").await?);
        assert!(!account_error(tx, first.id, "权限不足").await?);
        rows[0].count = Some(2);
        rows[1].name = "renamed.example".into();
        sync(tx, &first, &rows).await?;
        assert_eq!(account(tx, first.id).await?.revision, first.revision);
        assert!(account(tx, first.id).await?.error.is_empty());
        let row = zone(tx, id).await?;
        assert_eq!(
            (row.count, row.synced_at, row.group.as_str(), row.revision),
            (Some(7), Some(at), "生产", 2)
        );
        assert_eq!(snapshot(tx, id).await?, Some(vec![0, 1]));
        assert_eq!(snapshot(tx, sibling).await?, None);
        assert_eq!(due(tx, 5).await?, vec![sibling]);
        let edited = save(tx, &first, &rows[..1], true).await?;
        assert_eq!(edited.revision, first.revision + 1);
        assert!(sync(tx, &first, &[]).await.is_err());
        assert!(remove(tx, first.id, first.revision).await.is_err());
        assert!(zone(tx, sibling).await.is_err());
        assert_eq!(zone(tx, id).await?.group, "生产");
        assert_eq!(snapshot(tx, id).await?, None);
        assert_eq!(zone(tx, id).await?.count, Some(2));
        assert_eq!(due(tx, 5).await?, vec![id]);
        remove(tx, edited.id, edited.revision).await?;
        assert_eq!(first_account(tx).await?.unwrap().id, second.id);
        assert_eq!(snapshot(tx, other).await?, Some(vec![3]));
        assert_eq!(zone(tx, other).await?.account_id, second.id);
        sync(tx, &second, &[]).await?;
        assert!(index(tx).await?.1.is_empty());
        assert_eq!(snapshot(tx, other).await?, None);
        Ok(())
    })
    .await
    .unwrap();
}

async fn add_account(db: &Db, channel_id: Option<i64>) -> Account {
    db.run(async |tx| {
        let mut a = binding(next_account_id(tx).await?);
        a.channel_id = channel_id;
        save(tx, &a, &[Zone::new("zone-id", "example.com")], false).await
    })
    .await
    .unwrap()
}

async fn event(db: &Db, a: &Account) -> i64 {
    db.run(async |tx| {
        let id = start(tx, a, "example.com", "update", &[], 1).await?;
        finish(tx, id, "success", 1, "").await?;
        Ok(id)
    })
    .await
    .unwrap()
}

async fn get_event(db: &Db, id: i64) -> Value {
    db.read(async |tx| {
        let data = history(tx, &Filter::default()).await?;
        Ok(data["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == id)
            .unwrap()
            .clone())
    })
    .await
    .unwrap()
}

fn capacity() -> Arc<Semaphore> {
    Arc::new(Semaphore::new(16))
}

async fn admit(db: &Db, id: i64) {
    db.run(async |tx| {
        let (found, batch) = notifications::reserve(tx, capacity()).await?.unwrap();
        assert_eq!(found, id);
        assert!(batch.is_none());
        Ok(())
    })
    .await
    .unwrap();
}

async fn idle(db: &Db) {
    db.run(async |tx| {
        assert!(notifications::reserve(tx, capacity()).await?.is_none());
        Ok(())
    })
    .await
    .unwrap();
}

fn hook(path: &str) -> Edit {
    Edit {
        enabled: true,
        kind: "webhook".into(),
        name: "webhook".into(),
        secret: format!("http://127.0.0.1:1234/{path}"),
        ..Edit::default()
    }
}

fn team(member: i64) -> Edit {
    Edit {
        enabled: true,
        kind: "group".into(),
        name: "group".into(),
        members: Some(
            vec![member, 1]
                .into_iter()
                .map(|id| Member {
                    id,
                    to: String::new(),
                })
                .collect(),
        ),
        ..Edit::default()
    }
}

#[tokio::test]
async fn stale_and_duplicate_lists_never_remove_account_data() {
    let db = Db::test().await;
    let a = add_account(&db, None).await;
    let result = db
        .run(async |tx| {
            let z = Zone::new("dupe", "same.example");
            sync(tx, &a, &[z.clone(), z]).await
        })
        .await;
    assert!(result.is_err());
    let mut edited = a.clone();
    edited.provider = "aws".into();
    assert!(
        db.run(async |tx| save(tx, &edited, &[], false).await)
            .await
            .is_err()
    );
    let mut duplicate = a.clone();
    let result = db
        .run(async |tx| {
            duplicate.id = next_account_id(tx).await?;
            duplicate.revision = 0;
            save(tx, &duplicate, &[], false).await
        })
        .await;
    assert!(matches!(result, Err(Error(StatusCode::CONFLICT, _))));
    db.read(async |tx| {
        let (accounts, zones) = index(tx).await?;
        assert_eq!((accounts.len(), zones.len()), (1, 1));
        assert_eq!(zones[0].remote_id, "zone-id");
        Ok(())
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn restart_releases_uncertain_changes_without_replaying_dns_or_claimed_notifications() {
    let db = Db::test().await;
    let a = add_account(&db, Some(1)).await;
    let id = db
        .run(async |tx| start(tx, &a, "example.com", "delete", &[], 1).await)
        .await
        .unwrap();
    idle(&db).await;
    assert_eq!(get_event(&db, id).await["status"], "pending");
    let db = db.reopen().await;
    let item = get_event(&db, id).await;
    assert_eq!(item["notification"], "pending");
    assert_eq!(item["status"], "unknown");
    assert!(
        db.run(async |tx| finish(tx, id, "success", 1, "").await)
            .await
            .is_err()
    );
    admit(&db, id).await;
    let item = get_event(&db, id).await;
    assert_eq!(item["notification"], "queued");
    let db = db.reopen().await;
    idle(&db).await;
    let job = db.claim().await.unwrap().unwrap();
    assert_eq!(job.message.uuid, item["batch"]);
    assert!(job.message.content.contains("结果未知"));
    assert_eq!(get_event(&db, id).await["notification"], "sending");
    let db = db.reopen().await;
    idle(&db).await;
    assert!(db.claim().await.unwrap().is_none());
    assert_eq!(get_event(&db, id).await["notification"], "unknown");
}

#[tokio::test]
async fn fixed_routes_capture_members_and_survive_account_removal_without_retargeting() {
    let db = Db::test().await;
    let member = db.save(None, hook("original"), true).await.unwrap().id;
    let group = db.save(None, team(member), true).await.unwrap().id;
    let a = add_account(&db, Some(group)).await;
    assert!(db.delete(group).await.unwrap_err().1.contains("DNS"));
    let changed = event(&db, &a).await;
    db.save(Some(member), hook("changed"), true).await.unwrap();
    let db = db.reopen().await;
    admit(&db, changed).await;
    let failed = get_event(&db, changed).await;
    assert_eq!(failed["notification"], "failed");
    assert!(failed["notify_error"].as_str().unwrap().contains("已变更"));
    let deleted = event(&db, &a).await;
    db.run(async |tx| remove(tx, a.id, a.revision).await)
        .await
        .unwrap();
    db.delete(group).await.unwrap();
    admit(&db, deleted).await;
    let failed = get_event(&db, deleted).await;
    assert_eq!(failed["notification"], "failed");
    assert_eq!(failed["account"], a.name);
    assert!(failed["batch"].is_null());
    assert!(db.claim().await.unwrap().is_none());
}

#[tokio::test]
async fn deleted_group_failures_survive_until_the_last_result_is_removed() {
    let db = Db::test().await;
    let member = db.save(None, hook("member"), true).await.unwrap().id;
    let group = db.save(None, team(member), true).await.unwrap().id;
    let a = add_account(&db, Some(group)).await;
    let id = event(&db, &a).await;
    let next = event(&db, &a).await;
    admit(&db, id).await;
    idle(&db).await;
    let msg = db.claim().await.unwrap().unwrap().message;
    let first = msg.id;
    db.finish(
        msg,
        Some(Failure::Rejected("internal untrusted response".into())),
    )
    .await
    .unwrap();
    assert_eq!(db.delete_messages(Some(first), 0).await.unwrap(), 1);
    assert_eq!(get_event(&db, id).await["notification"], "queued");
    let msg = db.claim().await.unwrap().unwrap().message;
    let last = msg.id;
    db.finish(msg, None).await.unwrap();
    let item = get_event(&db, id).await;
    assert_eq!(item["notification"], "failed");
    assert!(!item.to_string().contains("untrusted"));
    assert_eq!(db.delete_messages(Some(last), 0).await.unwrap(), 1);
    assert_eq!(get_event(&db, id).await["notification"], "unknown");
    admit(&db, next).await;
}

#[tokio::test]
async fn disabled_notifications_and_account_actions_leave_searchable_history_only() {
    let db = Db::test().await;
    let mut a = add_account(&db, None).await;
    let admin = db
        .run(async |tx| {
            let id = start(tx, &a, "", "account", &[], 0).await?;
            finish(tx, id, "success", 0, "").await?;
            Ok(id)
        })
        .await
        .unwrap();
    a.notify = false;
    let muted = event(&db, &a).await;
    idle(&db).await;
    for id in [admin, muted] {
        assert_eq!(get_event(&db, id).await["notification"], "off");
    }
    db.read(async |tx| {
        let mut query = Filter {
            account_id: Some(a.id),
            limit: 1,
            q: a.name.clone(),
            ..Filter::default()
        };
        let data = history(tx, &query).await?;
        assert_eq!(data["total"], 2);
        assert_eq!(data["items"].as_array().unwrap().len(), 1);
        assert_eq!(data["items"][0]["id"], muted);
        query.page = 2;
        assert_eq!(history(tx, &query).await?["items"][0]["id"], admin);
        query.q = "EXAMPLE".into();
        let second = history(tx, &query).await?;
        assert_eq!(second["total"], 1);
        assert!(second["items"].as_array().unwrap().is_empty());
        query.status = "failed".into();
        assert_eq!(history(tx, &query).await?["total"], 0);
        query.status = "other".into();
        assert!(history(tx, &query).await.is_err());
        Ok(())
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn one_notification_per_batch_is_redacted_plaintext_without_automatic_sharing() {
    let db = Db::test().await;
    let mut cfg = db.settings().await.unwrap();
    cfg.share = true;
    cfg.base_url = "https://gateway.example.com".into();
    db.configure(cfg).await.unwrap();
    let mut a = add_account(&db, None).await;
    a.name = "<b>@all</b>".into();
    let before = Record {
        id: "sensitive-hash".into(),
        name: "www-01".into(),
        value: "192.0.2.1".into(),
        remark: "sensitive-note".into(),
        ..Record::default()
    };
    let after = Record {
        value: "192.0.2.2".into(),
        enabled: false,
        ttl: 120,
        ..before.clone()
    };
    let details = [
        Detail {
            before: Some(before),
            after: Some(after),
        },
        Detail {
            before: None,
            after: Some(Record {
                kind: "TXT".into(),
                name: "_acme-challenge".into(),
                value: "sensitive-token".into(),
                ..Record::default()
            }),
        },
    ];
    let id = db
        .run(async |tx| {
            let id = start(tx, &a, "example.com", "batch", &details, 2).await?;
            finish(tx, id, "partial", 1, "拒绝变更").await?;
            Ok(id)
        })
        .await
        .unwrap();
    let filter = Filter {
        q: "WWW-01".into(),
        status: "partial".into(),
        ..Filter::default()
    };
    let events = db
        .read(async |tx| history(tx, &filter).await)
        .await
        .unwrap();
    assert_eq!(events["total"], 1);
    assert!(!events.to_string().contains("sensitive-"));
    assert_eq!(events["items"][0]["details"][1]["after"]["value"], "已隐藏");
    admit(&db, id).await;
    let job = db.claim().await.unwrap().unwrap();
    assert!(job.message.share_url.is_none());
    assert!(db.settings().await.unwrap().share);
    assert_eq!(job.message.render_mode, "raw");
    for label in [
        "192.0.2.1",
        "192.0.2.2",
        "已停用",
        "TTL 120",
        "example.com",
        "UTC",
        "1 / 2",
        "拒绝变更",
        "已隐藏",
    ] {
        assert!(job.message.content.contains(label));
    }
    for unsafe_text in ["sensitive-", "<b>", "@all", "private.example"] {
        assert!(!job.message.content.contains(unsafe_text));
    }
    assert!(db.claim().await.unwrap().is_none());
    db.finish(job.message, None).await.unwrap();
    assert_eq!(get_event(&db, id).await["notification"], "success");
}

#[tokio::test]
async fn busy_synchronous_notifications_recheck_routes_and_never_repeat_after_restart() {
    let db = Db::test().await;
    let channel = db.save(None, hook("old"), true).await.unwrap().id;
    db.set_default(channel).await.unwrap();
    let mut cfg = db.settings().await.unwrap();
    cfg.persist = false;
    db.configure(cfg).await.unwrap();
    let mut a = add_account(&db, Some(channel)).await;
    let id = event(&db, &a).await;
    db.run(async |tx| {
        assert!(
            notifications::reserve(tx, Arc::new(Semaphore::new(0)))
                .await?
                .is_none()
        );
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(get_event(&db, id).await["notification"], "pending");
    db.save(Some(channel), hook("changed"), true).await.unwrap();
    admit(&db, id).await;
    assert_eq!(get_event(&db, id).await["notification"], "failed");
    a.channel_id = None;
    let id = event(&db, &a).await;
    db.save(Some(channel), hook("latest"), true).await.unwrap();
    let (reserved, batch) = db
        .run(async |tx| Ok(notifications::reserve(tx, capacity()).await?.unwrap()))
        .await
        .unwrap();
    assert_eq!(reserved, id);
    let batch = batch.unwrap();
    assert!(batch.jobs[0].channel.secret.ends_with("/latest"));
    assert_eq!(batch.jobs[0].message.id, 0);
    assert!(batch.permits.is_some());
    drop(batch);
    let db = db.reopen().await;
    idle(&db).await;
    assert_eq!(get_event(&db, id).await["notification"], "unknown");
    assert!(db.claim().await.unwrap().is_none());
}

#[tokio::test]
async fn full_queue_keeps_the_notice_pending_and_admits_it_once_when_space_returns() {
    let db = Db::test().await;
    let a = add_account(&db, None).await;
    let id = event(&db, &a).await;
    db.run(async |tx| {
        tx.execute(
            "INSERT INTO messages(channel_id,channel,kind,title,content,queued)
             SELECT 1,'inbox','inbox','','prior',true FROM generate_series(1,1024)",
            &[],
        )
        .await?;
        Ok(())
    })
    .await
    .unwrap();
    idle(&db).await;
    assert_eq!(get_event(&db, id).await["notification"], "pending");
    let claimed = db.claim().await.unwrap().unwrap();
    db.finish(claimed.message, None).await.unwrap();
    admit(&db, id).await;
    idle(&db).await;
    let saved = get_event(&db, id).await;
    assert_eq!(saved["notification"], "queued");
    let uuid = saved["batch"].as_str().unwrap();
    db.read(async |tx| {
        let n: i64 = tx
            .query_one("SELECT count(*) FROM messages WHERE batch=$1", &[&uuid])
            .await?
            .try_get(0)?;
        assert_eq!(n, 1);
        Ok(())
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn verification_records_and_transport_data_stay_out_of_history_and_notifications() {
    let db = Db::test().await;
    let a = add_account(&db, None).await;
    let row = Record {
        name: "_dnsauth".into(),
        kind: "CNAME".into(),
        value: "secret-validation.example".into(),
        ..Record::default()
    };
    let details = vec![
        Detail {
            before: Some(row),
            after: None
        };
        50
    ];
    let id = db
        .run(async |tx| {
            let id = start(tx, &a, "example.com", "external", &details, 200).await?;
            account_error(tx, a.id, "https://private.example/?token=secret-credential").await?;
            assert!(!account(tx, a.id).await?.error.contains("secret-"));
            finish(tx, id, "failed", 0, r#"{"error":"secret-upstream"}"#).await?;
            Ok(id)
        })
        .await
        .unwrap();
    assert!(!get_event(&db, id).await.to_string().contains("secret-"));
    admit(&db, id).await;
    let job = db.claim().await.unwrap().unwrap();
    assert!(!job.message.content.contains("secret-"));
    assert!(job.message.content.contains("150 条未展示"));
    assert!(job.message.content.chars().count() <= 12000);
}

#[tokio::test]
async fn expiry_batch_keeps_fixed_group_versions_separate_from_default_routes() {
    let db = Db::test().await;
    let channel = db.save(None, hook("fixed"), true).await.unwrap();
    let group = db.save(None, team(channel.id), true).await.unwrap();
    let fixed = add_account(&db, Some(group.id)).await;
    let default = add_account(&db, None).await;
    db.run(async |tx| {
        let at = now();
        tx.execute(
            "UPDATE dns_zones SET expiry_notify=true,expires_at=$1",
            &[&(at + 3600)],
        )
        .await?;
        expiry::enqueue(tx, at).await?;
        expiry::enqueue(tx, at).await?;
        let rows = tx
            .query(
                "SELECT c.account_id,n.channel_id,n.route_versions FROM dns_changes c
             JOIN dns_notifications n ON n.change_id=c.id
             WHERE c.action='expiry' AND c.status='success' AND n.status='pending'
             ORDER BY c.account_id",
                &[],
            )
            .await?;
        assert_eq!(rows.len(), 2);
        for (row, account) in rows.iter().zip([fixed, default]) {
            assert_eq!(row.try_get::<_, i64>(0)?, account.id);
            assert_eq!(row.try_get::<_, Option<i64>>(1)?, account.channel_id);
            assert_eq!(
                row.try_get::<_, Option<String>>(2)?,
                dispatch::route_versions(tx, account.channel_id).await?
            );
        }
        Ok(())
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn expiry_notices_use_the_account_route_once_per_stage_and_reset_on_renewal() {
    let db = Db::test().await;
    let account = add_account(&db, Some(1)).await;
    let first = db
        .run(async |tx| {
            let z = zone(tx, 1).await?;
            let at = now();
            let day = 86_400;
            let end = at + 31 * day;
            let count = async || -> Result<i64> {
                Ok(tx
                    .query_one(
                        "SELECT count(*) FROM dns_notifications WHERE channel_id=1",
                        &[],
                    )
                    .await?
                    .try_get(0)?)
            };
            expiry::save_dates(tx, &z, Some(at - day), Some(end), false).await?;
            expiry::enqueue(tx, end - day).await?;
            assert_eq!(count().await?, 0);
            group(tx, 1, z.revision, "", None, Some(true)).await?;
            let z = zone(tx, 1).await?;
            assert!(expiry::due(tx).await?.is_empty());
            expiry::enqueue(tx, at).await?;
            assert_eq!(count().await?, 0);
            for (days, expected) in [(30, 1), (7, 2), (1, 3), (0, 3)] {
                for _ in 0..2 {
                    expiry::save_dates(tx, &z, None, Some(end), false).await?;
                    expiry::enqueue(tx, end - days * day).await?;
                    assert_eq!(count().await?, expected);
                }
            }
            let renewed = end + 365 * day;
            expiry::save_dates(tx, &z, None, Some(renewed), false).await?;
            expiry::enqueue(tx, renewed - 3 * day).await?;
            assert_eq!(count().await?, 4);
            assert_eq!(zone(tx, 1).await?.registered_at, Some(at - day));
            sync(tx, &account, &[Zone::new("zone-id", "another.org")]).await?;
            let changed = zone(tx, 1).await?;
            assert!(!changed.expiry_notify);
            assert!(changed.expires_at.is_none());
            Ok(tx
                .query_one("SELECT min(change_id) FROM dns_notifications", &[])
                .await?
                .try_get(0)?)
        })
        .await
        .unwrap();
    admit(&db, first).await;
    db.read(async |tx| {
        let m = tx
            .query_one("SELECT title,content FROM messages WHERE channel_id=1", &[])
            .await?;
        assert!(m.get::<_, String>(0).contains("example.com"));
        assert!(m.get::<_, String>(1).contains("到期时间"));
        Ok(())
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn import_queue_is_idempotent_and_preserves_manual_dates() {
    let db = Db::test().await;
    let account = add_account(&db, None).await;
    db.run(async |tx| {
        let queued = expiry::pending(tx).await?;
        assert_eq!(queued.len(), 1);
        let zone_row = &queued[0];
        assert_eq!(expiry::queue(tx, &[zone_row.id]).await?, 0);
        expiry::save_dates(tx, zone_row, None, Some(1893456000), true).await?;
        group(tx, zone_row.id, zone_row.revision, "", None, None).await?;
        expiry::failed(tx, zone_row, "late").await?;
        assert!(
            expiry::save_dates(tx, zone_row, None, Some(1900000000), false)
                .await
                .is_err()
        );
        assert_eq!(expiry::queue(tx, &[zone_row.id]).await?, 0);
        sync(tx, &account, &[Zone::new("zone-id", "example.com")]).await?;
        assert!(expiry::pending(tx).await?.is_empty());
        let saved = zone(tx, zone_row.id).await?;
        assert_eq!(saved.expires_at, Some(1893456000));
        assert!(saved.rdap_error.is_empty());
        sync(tx, &account, &[Zone::new("zone-id", "changed.example")]).await?;
        let changed = expiry::pending(tx).await?;
        assert_eq!(changed[0].name, "changed.example");
        assert!(!changed[0].manual_dates);
        Ok(())
    })
    .await
    .unwrap();
}
