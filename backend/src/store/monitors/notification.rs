//! Monitor templates only supply plain-text title and content. No endpoint,
//! response body, assertion, credential or delivery setting is a variable.
use super::*;
use crate::{
    input::{Body, Plan},
    template::{self, Vars},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preview {
    name: String,
    kind: String,
    #[serde(default)]
    alert_title: String,
    #[serde(default)]
    alert_content: String,
}

async fn utc(
    db: &Transaction<'_>,
    at: i64,
    expires: Option<i64>,
) -> Result<(String, Option<String>)> {
    let row = db.query_one(
        "SELECT to_char(to_timestamp($1::bigint) AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI:SS') || ' UTC',
                to_char(to_timestamp($2::bigint) AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI:SS') || ' UTC'",
        &[&at,&expires],
    ).await?;
    Ok((row.try_get(0)?, row.try_get(1)?))
}

struct Event<'a> {
    kind: &'a str,
    time: String,
    elapsed: i64,
    reason: Option<&'a str>,
    ms: Option<i64>,
    expires: Option<String>,
}

impl Event<'_> {
    fn default_input(&self, name: &str) -> Input {
        let title = format!("{name} {}", self.label());
        let mut content = format!("{title}\n监控时间：{}", self.time);
        if self.kind == "certificate" {
            content.push_str(&format!("\n证书到期时间：{}", self.expires()));
        } else {
            if let Some(reason) = self.reason {
                content.push_str(&format!("\n故障原因：{reason}"));
            }
            if self.kind != "down" {
                content.push_str(&format!("\n故障持续：{}", self.duration()));
            }
        }
        Input {
            title,
            content,
            ..Default::default()
        }
    }

    fn label(&self) -> &'static str {
        match self.kind {
            "recovery" => "已恢复",
            "reminder" => "故障持续中",
            "certificate" => "证书即将到期",
            _ => "发生故障",
        }
    }

    fn expires(&self) -> &str {
        self.expires.as_deref().unwrap_or("—")
    }

    fn duration(&self) -> String {
        format!("{} 分 {} 秒", self.elapsed / 60, self.elapsed % 60)
    }

    fn render(&self, cfg: &Config) -> Result<Body> {
        let vars: Vars = [
            ("name".into(), cfg.name.clone()),
            ("event".into(), self.label().into()),
            ("reason".into(), self.reason.unwrap_or("—").into()),
            ("time".into(), self.time.clone()),
            ("duration".into(), self.duration()),
            (
                "latency".into(),
                self.ms.map_or_else(|| "—".into(), |ms| format!("{ms} ms")),
            ),
            ("expires".into(), self.expires().into()),
        ]
        .into();
        let mut input = self.default_input(&cfg.name);
        for (field, source) in [
            (&mut input.title, &cfg.alert_title),
            (&mut input.content, &cfg.alert_content),
        ] {
            if !source.trim().is_empty() {
                let Value::String(text) = template::render(&Value::String(source.clone()), &vars)?
                else {
                    return Err(invalid("监控模板仅支持纯文本"));
                };
                *field = text;
            }
        }
        Ok(input.normalize(false)?.body)
    }
}

fn sample(kind: &str) -> Result<Event<'_>> {
    let failed = match kind {
        "down" | "reminder" => true,
        "recovery" | "certificate" => false,
        _ => return Err(invalid("未知监控事件")),
    };
    Ok(Event {
        kind,
        time: "2027-01-02 14:38:42 UTC".into(),
        elapsed: if matches!(kind, "reminder" | "recovery") {
            386
        } else {
            0
        },
        reason: failed.then_some("HTTP 502 Bad Gateway"),
        ms: Some(126),
        expires: Some("2027-01-09 14:38:42 UTC".into()),
    })
}

pub fn validate(cfg: &Config) -> Result<()> {
    if cfg.alert_title.chars().count() > 200
        || cfg.alert_title.chars().any(char::is_control)
        || cfg.alert_content.chars().count() > 12000
        || cfg.alert_content.contains('\0')
    {
        return Err(invalid("告警标题限单行 200 字符，正文最多 12000 字符"));
    }
    sample("down")?.render(cfg)?;
    Ok(())
}

pub async fn preview(db: &Transaction<'_>, input: Preview) -> Result<Body> {
    let name = input.name.trim();
    if !(1..=80).contains(&name.chars().count()) || name.chars().any(char::is_control) {
        return Err(invalid("监控名称应为 1 至 80 个字符"));
    }
    let cfg = Config {
        name: name.into(),
        alert_title: input.alert_title,
        alert_content: input.alert_content,
        ..Default::default()
    };
    validate(&cfg)?;
    example(db, &cfg, &input.kind).await
}

async fn example(db: &Transaction<'_>, cfg: &Config, kind: &str) -> Result<Body> {
    let at = now();
    let mut event = sample(kind)?;
    (event.time, event.expires) = utc(db, at, Some(at + 7 * DAY)).await?;
    event.render(cfg)
}

pub async fn test_plan(db: &Transaction<'_>, id: i64) -> Result<(Option<i64>, Plan)> {
    let cfg = get(db, id).await?.config;
    let body = example(db, &cfg, "down").await?;
    // Some transports omit the title, so mark both fields as synthetic.
    let input = Input {
        title: format!("【测试】{}", body.title)
            .chars()
            .take(200)
            .collect(),
        content: format!("【测试】{}", body.content)
            .chars()
            .take(12000)
            .collect(),
        ..Default::default()
    };
    Ok((cfg.channel_id, input.normalize(false)?))
}

pub async fn enqueue(
    db: &Transaction<'_>,
    id: i64,
    cfg: &Config,
    s: &State,
    kind: &str,
    at: i64,
    started: i64,
) -> Result<()> {
    let muted = cfg.muted(at);
    let reason = if kind == "certificate" {
        None
    } else {
        s.reason.as_deref()
    };
    let (snapshot, versions) = if muted {
        (None, None)
    } else {
        let (time, expires) = utc(db, at, s.cert_expires_at).await?;
        let event = Event {
            kind,
            time,
            elapsed: at.saturating_sub(started).max(0),
            reason,
            ms: s.ms,
            expires,
        };
        // A real diagnostic may be longer than the preview. Falling back
        // preserves the incident and notification in the same transaction.
        let body = event.render(cfg).unwrap_or_else(|_| {
            let input = event.default_input(&cfg.name);
            Body {
                title: input.title,
                content: input.content.chars().take(12000).collect(),
                ..Default::default()
            }
        });
        (
            Some(body),
            alerts::route_versions(db, cfg.channel_id).await?,
        )
    };
    db.execute(
        "INSERT INTO monitor_alerts(monitor_id,kind,at,started,reason,name,
                 channel_id,status,custom_title,custom_content,route_versions)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)",
        &[
            &id,
            &kind,
            &at,
            &started,
            &reason,
            &cfg.name,
            &cfg.channel_id,
            &if muted { "muted" } else { "pending" },
            &snapshot.as_ref().map(|body| &body.title),
            &snapshot.as_ref().map(|body| &body.content),
            &versions,
        ],
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tokio::sync::Semaphore;

    #[tokio::test]
    async fn previews_only_expand_supported_variables_once() {
        Db::test()
            .await
            .read(async |db| {
                let parsed = |kind: &str, content: &str| Preview {
                    name: "站点 $event".into(),
                    kind: kind.into(),
                    alert_title: "$name $$ $event".into(),
                    alert_content: content.into(),
                };
                let body = preview(
                    db,
                    parsed("reminder", "$reason · $duration · $latency · $time"),
                )
                .await
                .unwrap();
                assert_eq!(body.title, "站点 $event $ 故障持续中");
                assert!(
                    body.content
                        .starts_with("HTTP 502 Bad Gateway · 6 分 26 秒 · 126 ms")
                );
                assert!(body.content.ends_with(" UTC"));
                assert_eq!(body.render_mode, "raw");
                assert!(body.url.is_empty() && body.to.is_empty());
                for content in ["$target", "$url", "$body", "$", "$unknown", "\0"] {
                    assert!(preview(db, parsed("down", content)).await.is_err());
                }
                assert!(preview(db, parsed("not-an-event", "")).await.is_err());
                let body = preview(db, parsed("certificate", "")).await.unwrap();
                assert!(body.content.contains("证书到期时间"));
                assert!(body.content.ends_with(" UTC"));
                Ok(())
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn pending_alerts_use_frozen_text_and_muted_events_never_store_it() {
        let db = Db::test().await;
        db.run(async |db| {
            let cfg = Config {
                name: "web".into(),
                target: "https://example.com/?secret=hidden".into(),
                alert_title: "$name · $event".into(),
                alert_content: "$expires / $latency".into(),
                ..Default::default()
            };
            save(db, None, cfg, false).await?;
            let (_, plan) = test_plan(db, 1).await?;
            assert!(plan.body.title.starts_with("【测试】web"));
            assert!(plan.body.content.starts_with("【测试】"));
            assert_eq!(detail(db, 1).await?["alerts"], json!([]));
            let mut m = get(db, 1).await?;
            m.config.revision = Some(membership::edit_revision(db, &m).await?);
            let mut cfg = m.config;
            let s = State {
                ms: Some(14),
                cert_expires_at: Some(86400),
                ..Default::default()
            };
            enqueue(db, 1, &cfg, &s, "certificate", 100, 100).await?;
            cfg.mute_until = Some(150);
            cfg.alert_content = "updated".into();
            enqueue(db, 1, &cfg, &s, "down", 110, 110).await?;
            save(db, Some(1), cfg, false).await?;
            reserve_alert(db, Arc::new(Semaphore::new(1)))
                .await?
                .unwrap();
            let msg = db
                .query_one("SELECT title,content FROM messages", &[])
                .await?;
            let title: &str = msg.try_get(0)?;
            let content: &str = msg.try_get(1)?;
            assert_eq!(title, "web · 证书即将到期");
            assert_eq!(content, "1970-01-02 00:00:00 UTC / 14 ms");
            assert_eq!(detail(db, 1).await?["alerts"][0]["status"], "muted");
            let retained: i64 = db
                .query_one(
                    "SELECT count(*) FROM monitor_alerts
                 WHERE custom_title IS NOT NULL OR custom_content IS NOT NULL",
                    &[],
                )
                .await?
                .try_get(0)?;
            assert_eq!(retained, 0);
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn oversized_diagnostic_uses_default_text_in_the_delivered_message() {
        let db = Db::test().await;
        db.run(async |db| {
            let cfg = Config {
                name: "web".into(),
                kind: Kind::Heartbeat,
                alert_title: "$reason".repeat(9),
                ..Default::default()
            };
            save(db, None, cfg, false).await?;
            let cfg = get(db, 1).await?.config;
            let s = State {
                reason: Some("x".repeat(50)),
                ..Default::default()
            };
            enqueue(db, 1, &cfg, &s, "down", 100, 100).await?;
            let title: String = db
                .query_one("SELECT custom_title FROM monitor_alerts", &[])
                .await?
                .try_get(0)?;
            assert_eq!(title, "web 发生故障");
            reserve_alert(db, Arc::new(Semaphore::new(1)))
                .await?
                .unwrap();
            let sent: String = db
                .query_one("SELECT title FROM messages", &[])
                .await?
                .try_get(0)?;
            assert_eq!(sent, title);
            Ok(())
        })
        .await
        .unwrap();
    }
}
