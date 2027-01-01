use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::Url;

// Only these two fields are public. General settings stay behind admin authentication.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteInfo {
    pub name: String,
    pub logo: String,
}

// The console rasterizes uploads locally. Only accept small, decodable PNGs, never
// remote URLs or active markup, since the logo is also embedded on public pages.
fn validate_logo(logo: &str) -> Result<()> {
    if logo.is_empty() {
        return Ok(());
    }
    let bad_logo = || invalid("Logo 必须是宽高不超过 96 像素的 PNG 图片");
    let encoded = logo
        .strip_prefix("data:image/png;base64,")
        .ok_or_else(bad_logo)?;
    let bytes = STANDARD.decode(encoded).map_err(|_| bad_logo())?;
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_limits(png::Limits { bytes: 1024 * 1024 });
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    let mut reader = decoder.read_info().map_err(|_| bad_logo())?;
    let info = reader.info();
    if info.width > 96 || info.height > 96 || info.animation_control.is_some() {
        return Err(bad_logo());
    }
    let mut buffer = vec![0; reader.output_buffer_size().ok_or_else(bad_logo)?];
    reader.next_frame(&mut buffer).map_err(|_| bad_logo())?;
    reader.finish().map_err(|_| bad_logo())
}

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
pub struct Settings<Hours = u32> {
    pub persist: bool,
    pub share: bool,
    #[serde(default)]
    pub share_hours: Hours,
    pub base_url: String,
    pub retention_days: u32,
    pub rpm: u32,
    #[serde(default)]
    pub idempotency_hours: Hours,
}

pub(super) fn read_settings(db: &sql::Connection) -> Result<Settings> {
    Ok(db.query_row(
        "SELECT persist,share,base_url,retention_days,rpm,idempotency_hours,share_hours FROM settings WHERE id=1",
        [],
        |r| {
            Ok(Settings {
                persist: r.get(0)?,
                share: r.get(1)?,
                base_url: r.get(2)?,
                retention_days: r.get(3)?,
                rpm: r.get(4)?,
                idempotency_hours: r.get(5)?,
                share_hours: r.get(6)?,
            })
        },
    )?)
}

impl Db {
    pub async fn site(&self) -> Result<SiteInfo> {
        self.run(|db| {
            Ok(
                db.query_row("SELECT name,logo FROM site WHERE id=1", [], |r| {
                    Ok(SiteInfo {
                        name: r.get(0)?,
                        logo: r.get(1)?,
                    })
                })?,
            )
        })
        .await
    }

    pub async fn update_site(&self, mut info: SiteInfo) -> Result<SiteInfo> {
        info.name = info.name.trim().to_owned();
        if info.name.is_empty()
            || info.name.chars().count() > 32
            || info.name.contains(char::is_control)
        {
            return Err(invalid("网站名称应为 1 至 32 个字符，不能含换行或控制字符"));
        }
        validate_logo(&info.logo)?;
        self.run(move |db| {
            db.execute(
                "UPDATE site SET name=?1,logo=?2 WHERE id=1",
                params![info.name, info.logo],
            )?;
            Ok(info)
        })
        .await
    }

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

    pub async fn configure(&self, mut cfg: Settings<impl Into<Option<u32>>>) -> Result<Settings> {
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
        // Older consoles omit both lifetimes. Keep the stored limits atomically
        // so updating another setting cannot silently create permanent links.
        let share_hours = cfg.share_hours.into();
        let idempotency_hours = cfg.idempotency_hours.into();
        if share_hours.is_some_and(|n| n > 87600) {
            return Err(invalid("分享有效期最多 87600 小时，0 表示长期有效"));
        }
        if idempotency_hours.is_some_and(|n| !(1..=168).contains(&n)) {
            return Err(invalid("幂等有效期需为 1 至 168 小时"));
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
                tx.execute("UPDATE messages SET link=NULL,share_expires_at=NULL WHERE link IS NOT NULL OR share_expires_at IS NOT NULL", [])?;
            }
            tx.execute(
                "UPDATE settings SET persist=?,share=?,base_url=?,retention_days=?,rpm=?,
                 idempotency_hours=coalesce(?,idempotency_hours),share_hours=coalesce(?,share_hours)
                 WHERE id=1",
                params![
                    cfg.persist,
                    cfg.share,
                    cfg.base_url,
                    cfg.retention_days,
                    cfg.rpm,
                    idempotency_hours,
                    share_hours
                ],
            )?;
            let saved = read_settings(&tx)?;
            tx.commit()?;
            Ok(saved)
        })
        .await
    }

    pub async fn prune(&self) -> Result<usize> {
        self.run(|db| {
            db.execute(
                "DELETE FROM idempotency WHERE expires_at<=unixepoch() AND NOT EXISTS(
                    SELECT 1 FROM messages WHERE batch=idempotency.batch AND status='pending'
                 )",
                [],
            )?;
            let revoked = db.execute(
                "UPDATE messages SET link=NULL WHERE link IS NOT NULL AND share_expires_at<=unixepoch()",
                [],
            )?;
            let days = read_settings(db)?.retention_days;
            if days == 0 {
                return Ok(revoked);
            }
            Ok(revoked + db.execute(
                "DELETE FROM messages WHERE status!='pending' AND created_at<unixepoch()-(?*86400)",
                [days],
            )?)
        })
        .await
    }
}
