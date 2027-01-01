use super::*;
use reqwest::Url;

pub struct GithubBinding {
    pub origin: String,
    pub client_id: String,
    pub client_secret: String,
    pub user_id: i64,
    pub login: String,
}

#[derive(Serialize)]
pub struct LoginMethods {
    pub github: bool,
    pub token_login: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    login: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    user_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    origin: Option<String>,
}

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
    pub async fn login_methods(&self, admin: bool) -> Result<LoginMethods> {
        self.run(move |db| {
            Ok(db
                .query_row(
                    "SELECT token_login,login,user_id,origin FROM github_auth WHERE id=1",
                    [],
                    |r| {
                        Ok(LoginMethods {
                            github: true,
                            token_login: r.get(0)?,
                            login: if admin { Some(r.get(1)?) } else { None },
                            user_id: if admin {
                                Some(r.get::<_, i64>(2)?.to_string())
                            } else {
                                None
                            },
                            origin: if admin { Some(r.get(3)?) } else { None },
                        })
                    },
                )
                .optional()?
                .unwrap_or(LoginMethods {
                    github: false,
                    token_login: true,
                    login: None,
                    user_id: None,
                    origin: None,
                }))
        })
        .await
    }

    pub async fn set_token_login(&self, enabled: bool) -> Result<()> {
        self.run(move |db| {
            if db.execute("UPDATE github_auth SET token_login=? WHERE id=1", [enabled])? == 0 {
                return Err(invalid("请先绑定 GitHub 账号"));
            }
            Ok(())
        })
        .await
    }

    pub async fn github(&self) -> Result<Option<GithubBinding>> {
        self.run(|db| {
            Ok(db.query_row(
                "SELECT origin,client_id,client_secret,user_id,login FROM github_auth WHERE id=1",
                [],
                |r| Ok(GithubBinding {
                    origin: r.get(0)?,
                    client_id: r.get(1)?,
                    client_secret: r.get(2)?,
                    user_id: r.get(3)?,
                    login: r.get(4)?,
                }),
            ).optional()?)
        })
        .await
    }

    pub async fn bind_github(&self, binding: GithubBinding) -> Result<()> {
        self.run(move |db| {
            if db.execute(
                "INSERT INTO github_auth(id,origin,client_id,client_secret,user_id,login)
                 VALUES(1,?,?,?,?,?) ON CONFLICT(id) DO NOTHING",
                params![
                    binding.origin,
                    binding.client_id,
                    binding.client_secret,
                    binding.user_id,
                    binding.login
                ],
            )? == 0
            {
                return Err(Error(StatusCode::CONFLICT, "请先解除现有 GitHub 绑定"));
            }
            Ok(())
        })
        .await
    }

    pub async fn unbind_github(&self) -> Result<()> {
        self.run(|db| {
            db.execute("DELETE FROM github_auth", [])?;
            Ok(())
        })
        .await
    }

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
            if !cfg.persist {
                let default =
                    tx.query_row("SELECT id FROM channels WHERE is_default=1", [], |r| {
                        r.get(0)
                    })?;
                channels::check_default_storage(&tx, &by_id(&tx, default)?)?;
            }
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
