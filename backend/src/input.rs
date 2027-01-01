//! Normalise API and console requests before opening a dispatch transaction.
use crate::{Result, invalid};
use serde::{Deserialize, Serialize};

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Input {
    pub title: String,
    pub description: String,
    pub content: String,
    pub desp: String,
    pub short: String,
    pub openid: String,
    pub to: String,
    pub url: String,
    #[serde(alias = "format")]
    pub render_mode: String,
    pub channel: Option<String>,
    pub channels: Option<Vec<String>>,
    #[serde(rename = "async")]
    pub asynchronous: bool,
    pub token: Option<String>,
}

#[derive(Default, Clone, Serialize)]
pub struct Body {
    pub title: String,
    pub description: String,
    pub content: String,
    pub url: String,
    pub to: String,
    pub render_mode: String,
}

impl Body {
    // Templates need both fields, but human-readable messages should show
    // a summary used as the fallback body only once.
    pub fn summary(&self) -> &str {
        if self.description == self.content {
            ""
        } else {
            &self.description
        }
    }
}

#[derive(Serialize)]
pub struct Plan {
    pub names: Vec<String>,
    pub body: Body,
    pub queued: bool,
    #[serde(skip)]
    pub idempotency: Option<String>,
}

impl Input {
    pub fn normalize(self, legacy: bool) -> Result<Plan> {
        let mut names = match (self.channel, self.channels) {
            (Some(_), Some(_)) => return Err(invalid("请只使用 channel 或 channels 其中一个字段")),
            (Some(s), None) if s.is_empty() && legacy => Vec::new(),
            (Some(s), None) => s.split(',').map(str::to_owned).collect(),
            (None, Some(v)) if v.is_empty() => return Err(invalid("请选择通道")),
            (None, Some(v)) => v,
            (None, None) => Vec::new(),
        };
        if names.len() > 16 {
            return Err(invalid("一次最多发送到 16 个通道"));
        }
        for name in &mut names {
            *name = name.trim().to_owned();
            if name.is_empty() {
                return Err(invalid("通道名称不能为空"));
            }
        }
        let mut seen = std::collections::HashSet::new();
        names.retain(|name| seen.insert(name.clone()));
        let title = self.title.trim().to_owned();
        let mut desc = if self.description.is_empty() {
            self.short
        } else {
            self.description
        };
        // v0.1 used desp as an alias for description. ServerChan uses it
        // for the body instead, with short as the summary.
        if !legacy && desc.is_empty() && !self.content.is_empty() {
            desc = self.desp.clone();
        }
        let content = if self.content.is_empty() {
            self.desp
        } else {
            self.content
        };
        let has_body = !content.trim().is_empty();
        let render_mode = match self.render_mode.as_str() {
            "" if legacy && has_body => "markdown",
            "" | "raw" | "text" => "raw",
            "code" => "code",
            "markdown" => "markdown",
            _ => return Err(invalid("正文格式可选 raw、markdown 或 code")),
        };
        if title.chars().count() > 200
            || (!has_body && desc.trim().is_empty())
            || content.chars().count() + desc.chars().count() > 12000
            || [&title, &desc, &content]
                .into_iter()
                .any(|s| s.contains('\0'))
        {
            return Err(invalid(
                "标题最多 200 个字符，摘要与正文共 1 至 12000 个字符",
            ));
        }
        if !self.url.is_empty() && !safe_link(&self.url) {
            return Err(invalid("链接需为不含凭证的 HTTP(S) 地址"));
        }
        let to = if self.to.is_empty() {
            self.openid
        } else {
            self.to
        };
        if to.len() > 2048 || to.chars().any(char::is_control) {
            return Err(invalid("接收人格式有误"));
        }
        Ok(Plan {
            names,
            queued: self.asynchronous,
            idempotency: None,
            body: Body {
                title,
                content: if has_body { content } else { desc.clone() },
                description: desc,
                url: self.url,
                to,
                render_mode: render_mode.into(),
            },
        })
    }
}

pub fn safe_link(s: &str) -> bool {
    s.len() <= 2048
        && !s.chars().any(|c| c.is_control() || c.is_whitespace())
        && reqwest::Url::parse(s).is_ok_and(|u| {
            matches!(u.scheme(), "http" | "https")
                && u.host_str().is_some()
                && u.username().is_empty()
                && u.password().is_none()
        })
}
