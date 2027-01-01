use super::*;
use reqwest::Url;

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub persist: bool,
    pub share: bool,
    pub base_url: String,
    pub retention_days: u32,
    pub rpm: u32,
}

pub(super) fn read_settings(db: &sql::Connection) -> Result<Settings> {
    Ok(db.query_row(
        "SELECT persist,share,base_url,retention_days,rpm FROM settings WHERE id=1",
        [],
        |r| {
            Ok(Settings {
                persist: r.get(0)?,
                share: r.get(1)?,
                base_url: r.get(2)?,
                retention_days: r.get(3)?,
                rpm: r.get(4)?,
            })
        },
    )?)
}

impl Db {
    pub async fn settings(&self) -> Result<Settings> {
        self.run(|db| read_settings(db)).await
    }

    pub async fn configure(&self, mut cfg: Settings) -> Result<Settings> {
        cfg.base_url = cfg.base_url.trim().trim_end_matches('/').to_string();
        if cfg.share && (!cfg.persist || cfg.base_url.is_empty()) {
            return Err(invalid("分享消息需要开启记录保存并填写服务地址"));
        }
        if !cfg.base_url.is_empty() {
            let url = Url::parse(&cfg.base_url).map_err(|_| invalid("无效的服务地址"))?;
            if !matches!(url.scheme(), "http" | "https")
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some()
                || cfg.base_url.len() > 512
                || cfg.base_url.chars().any(char::is_whitespace)
            {
                return Err(invalid(
                    "请填写无认证信息、查询参数或片段的 HTTP(S) 服务地址",
                ));
            }
        }
        if cfg.retention_days > 3650 || !(1..=60000).contains(&cfg.rpm) {
            return Err(invalid(
                "保留天数应为 0 至 3650，每分钟请求上限为 1 至 60000",
            ));
        }
        self.run(move |db| {
            let tx = db.transaction()?;
            if !cfg.share || cfg.base_url != read_settings(&tx)?.base_url {
                tx.execute("UPDATE messages SET link=NULL WHERE link IS NOT NULL", [])?;
            }
            tx.execute(
                "UPDATE settings SET persist=?,share=?,base_url=?,retention_days=?,rpm=?
                 WHERE id=1",
                params![
                    cfg.persist,
                    cfg.share,
                    cfg.base_url,
                    cfg.retention_days,
                    cfg.rpm
                ],
            )?;
            tx.commit()?;
            Ok(cfg)
        })
        .await
    }

    pub async fn prune(&self) -> Result<usize> {
        self.run(|db| {
            let days = read_settings(db)?.retention_days;
            if days == 0 {
                return Ok(0);
            }
            Ok(db.execute(
                "DELETE FROM messages WHERE status!='pending' AND created_at<unixepoch()-(?*86400)",
                [days],
            )?)
        })
        .await
    }
}
