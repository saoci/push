use super::*;

#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(deny_unknown_fields)]
pub struct Window {
    pub start: i64,
    pub end: i64,
}

const MAX_TIME: i64 = 253402300799;

impl Config {
    pub(super) fn validate_rules(&self) -> Result<()> {
        if self.kind != Kind::Http && (self.cert_days != 0 || self.assertion.is_some()) {
            return Err(invalid("仅网站监控支持响应检查和证书提醒"));
        }
        if !(0..=365).contains(&self.cert_days) {
            return Err(invalid("证书提醒应为 0 至 365 天"));
        }
        if let Some(check) = &self.assertion {
            check.validate()?;
        }
        if self
            .maintenance
            .is_some_and(|w| w.start <= 0 || w.start >= w.end || w.end > MAX_TIME)
        {
            return Err(invalid("维护结束时间必须晚于开始时间"));
        }
        if self
            .mute_until
            .is_some_and(|v| !(1..=MAX_TIME).contains(&v))
        {
            return Err(invalid("静默结束时间无效"));
        }
        notification::validate(self)
    }

    pub(super) fn maintaining(&self, at: i64) -> bool {
        self.maintenance
            .is_some_and(|w| w.start <= at && at < w.end)
    }

    pub(super) fn muted(&self, at: i64) -> bool {
        self.mute_until.is_some_and(|end| end > at)
    }
}

impl Monitor {
    // A manual pause outlives a scheduled window. Entering maintenance cancels
    // any in-flight result by advancing the same revision as an edit.
    pub(super) async fn sync_rules(
        &mut self,
        db: &Transaction<'_>,
        at: i64,
        edited: bool,
    ) -> Result<()> {
        let paused = self.state.status == Status::Paused;
        let active = self.config.maintaining(at);
        let window = self.config.maintenance;
        let switching = !paused && active != (self.state.status == Status::Maintenance);
        if switching {
            close(db, self.id, at, "maintenance").await?;
            let s = &mut self.state;
            s.status = if active {
                Status::Maintenance
            } else {
                Status::Unknown
            };
            s.since = at;
            s.reason = None;
            s.streak = 0;
            s.deferred = false;
            s.last_alert = None;
            self.next_at = (!active).then(|| self.config.initial_due(at));
        }
        // On expiry of a silence request a new observation before deciding
        // whether a suppressed incident still needs notification.
        if self.config.mute_until.is_some_and(|until| until <= at) {
            self.config.mute_until = None;
        }
        if !paused && !active && !self.config.muted(at) && self.state.deferred {
            self.next_at = Some(if self.config.kind == Kind::Heartbeat {
                at - 1
            } else {
                at
            });
        }
        let next = window
            .into_iter()
            .flat_map(|w| [w.start, w.end])
            .chain(self.config.mute_until)
            .filter(|t| *t > at)
            .min();
        // A silence alone must not cancel an in-flight observation. The
        // completion path reads the latest silence before recording it.
        db.execute(
            "UPDATE monitors SET transition_at=$1,config=$2,channel_id=$3,next_at=$4 WHERE id=$5",
            &[
                &next,
                &encode(&self.config)?,
                &self.config.channel_id,
                &self.next_at,
                &self.id,
            ],
        )
        .await?;
        if edited || switching {
            self.write(db).await?;
        }
        Ok(())
    }
}

pub async fn mute(db: &Transaction<'_>, id: i64, until: Option<i64>) -> Result<()> {
    let at = now();
    if until.is_some_and(|t| t <= at || t > MAX_TIME) {
        return Err(invalid("静默结束时间应晚于当前时间"));
    }
    let mut m = get(db, id).await?;
    m.config.mute_until = until;
    m.sync_rules(db, at, false).await?;
    Ok(())
}

pub async fn transitions(db: &Transaction<'_>) -> Result<bool> {
    transitions_at(db, now()).await
}

async fn transitions_at(db: &Transaction<'_>, at: i64) -> Result<bool> {
    let rows = db.query(
        "SELECT id,config,state,next_at,revision,busy_until,transition_at FROM monitors WHERE transition_at<=$1",
        &[&at],
    ).await?;
    if rows.is_empty() {
        return Ok(false);
    }
    for row in rows {
        let mut m = read_monitor(&row)?;
        let due: i64 = row.try_get("transition_at")?;
        // The process may have been offline throughout the window. Don't
        // apply a pre-maintenance heartbeat deadline after it restarts.
        if let Some(w) = m.config.maintenance
            && due <= w.start
            && w.end <= at
        {
            m.sync_rules(db, w.start, false).await?;
        }
        m.sync_rules(db, at, false).await?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn website() -> Config {
        Config {
            name: "web".into(),
            target: "https://example.com".into(),
            failures: 1,
            recoveries: 1,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn maintenance_invalidates_probes_and_rearms_heartbeats_even_across_downtime() {
        let db = Db::test().await;
        db.run(async |db| {
            let start = now() + 100;
            let end = start + 600;
            let window = Some(Window { start, end });
            save(
                db,
                None,
                Config {
                    maintenance: window,
                    ..website()
                },
                false,
            )
            .await?;
            for name in ["backup", "manual"] {
                save(
                    db,
                    None,
                    Config {
                        name: name.into(),
                        kind: Kind::Heartbeat,
                        interval: 120,
                        grace: 10,
                        maintenance: window,
                        ..Default::default()
                    },
                    false,
                )
                .await?;
            }
            pause(db, 3, true).await?;
            let m = claim(db, 1, true).await?.unwrap();
            complete(db, m, 16, Some("HTTP 502".into())).await?;
            let stale = claim(db, 1, true).await?.unwrap();
            assert!(!transitions_at(db, start - 1).await?);
            assert!(transitions_at(db, start).await?);
            assert!(!complete(db, stale, 20, None).await?);
            let details = detail(db, 1).await?;
            assert_eq!(details["state"]["status"], "maintenance");
            assert_eq!(details["incidents"][0]["resolution"], "maintenance");
            assert_eq!(details["alerts"].as_array().unwrap().len(), 1);
            assert_eq!(details["day"], json!([0, 1]));
            assert_eq!(get(db, 2).await?.next_at, None);
            assert_eq!(get(db, 3).await?.state.status, Status::Paused);
            assert!(transitions_at(db, end).await?);
            assert_eq!(get(db, 1).await?.next_at, Some(end));
            assert_eq!(get(db, 2).await?.next_at, Some(end + 130));
            assert_eq!(get(db, 3).await?.next_at, None);
            assert!(!transitions_at(db, end + 1).await?);

            save(
                db,
                None,
                Config {
                    name: "missed window".into(),
                    kind: Kind::Heartbeat,
                    maintenance: window,
                    ..Default::default()
                },
                false,
            )
            .await?;
            assert!(transitions_at(db, end + 30).await?);
            assert_eq!(get(db, 4).await?.next_at, Some(end + 90));
            assert_eq!(detail(db, 4).await?["checks"], json!([]));
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn silence_keeps_inflight_observations_and_only_reports_ongoing_outages() {
        let db = Db::test().await;
        db.run(async |db| {
            let at = now() + 120;
            for id in [1, 2] {
                save(db, None, website(), false).await?;
                let ongoing = claim(db, id, true).await?.unwrap();
                mute(db, id, Some(at)).await?;
                complete(db, ongoing, 12, Some("HTTP 503".into())).await?;
                let info = detail(db, id).await?;
                assert_eq!(info["state"]["status"], "down");
                assert_eq!(info["alerts"][0]["status"], "muted");
                assert!(info["alerts"][0]["batch"].is_null());
                assert_eq!(info["day"], json!([0, 1]));
            }
            mute(db, 1, None).await?;
            let recovered = claim(db, 1, false).await?.unwrap();
            complete(db, recovered, 15, None).await?;
            assert_eq!(detail(db, 1).await?["alerts"].as_array().unwrap().len(), 1);
            assert_eq!(get(db, 1).await?.state.status, Status::Up);

            assert!(transitions_at(db, at).await?);
            let mut m = get(db, 2).await?;
            assert_eq!(m.config.mute_until, None);
            assert_eq!(m.next_at, Some(at));
            for i in 0..3 {
                m.record(db, at + i, Some(17), Some("HTTP 503".into()))
                    .await?;
            }
            m.record(db, at + 3, Some(18), None).await?;
            let info = detail(db, 2).await?;
            assert_eq!(info["alerts"].as_array().unwrap().len(), 3);
            assert_eq!(info["alerts"][1]["kind"], "down");
            assert_eq!(info["alerts"][1]["status"], "pending");
            assert_eq!(info["alerts"][0]["kind"], "recovery");
            assert_eq!(info["incidents"].as_array().unwrap().len(), 1);
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn certificate_warning_is_once_per_expiry_and_never_an_outage() {
        let db = Db::test().await;
        db.run(async |db| {
            let at = now();
            save(
                db,
                None,
                Config {
                    cert_days: 7,
                    mute_until: Some(at + 10),
                    ..website()
                },
                false,
            )
            .await?;
            let mut m = get(db, 1).await?;
            for (delta, remaining, total) in [
                (0, DAY, 0),
                (11, 8 * DAY, 0),
                (12, 7 * DAY, 1),
                (13, 7 * DAY - 1, 1),
                (14, 0, 1),
                (15, 6 * DAY, 2),
                // The first node serves its original certificate again.
                (16, 7 * DAY - 4, 2),
                (17, 6 * DAY - 2, 2),
            ] {
                m.state.cert_expires_at = Some(at + delta + remaining);
                m.record(db, at + delta, Some(10), None).await?;
                let info = detail(db, 1).await?;
                assert_eq!(info["alerts"].as_array().unwrap().len(), total);
                assert_eq!(info["incidents"], json!([]));
                assert_eq!(info["state"]["status"], "up");
                m = get(db, 1).await?;
            }
            assert_eq!(detail(db, 1).await?["alerts"][0]["kind"], "certificate");
            pause(db, 1, true).await?;
            pause(db, 1, false).await?;
            let mut m = get(db, 1).await?;
            m.state.cert_expires_at = Some(at + 12 + 7 * DAY);
            m.record(db, at + 18, Some(10), None).await?;
            assert_eq!(detail(db, 1).await?["alerts"].as_array().unwrap().len(), 2);

            m.config.revision = Some(membership::edit_revision(db, &m).await?);
            m.config.target = "https://other.example.com".into();
            save(db, Some(1), m.config, false).await?;
            let mut m = get(db, 1).await?;
            m.state.cert_expires_at = Some(at + 12 + 7 * DAY);
            m.record(db, at + 19, Some(10), None).await?;
            assert_eq!(detail(db, 1).await?["alerts"].as_array().unwrap().len(), 3);
            Ok(())
        })
        .await
        .unwrap();
    }
}
