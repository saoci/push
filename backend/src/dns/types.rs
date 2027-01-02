use super::Client;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub type Credentials = BTreeMap<String, String>;
pub type DnsResult<T> = std::result::Result<T, DnsError>;

// Never include an upstream error string or request URL in an error.
// Upstreams sometimes echo the password, authorization token or record value.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum DnsError {
    Auth,
    Invalid(&'static str),
    Rejected(&'static str),
    Unknown(&'static str),
}
pub const BAD_REPLY: DnsError = DnsError::Unknown("无法确认 DNS 服务商返回的数据");
pub const REJECTED: DnsError = DnsError::Rejected("DNS 服务商拒绝了请求，请检查权限及参数");
pub const TOO_MANY: DnsError = DnsError::Invalid("结果过多或服务商分页异常，已停止同步");
pub const MAX_ITEMS: usize = 50_000;
pub const MAX_PAGES: usize = 500;

impl DnsError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Auth => "DNS 账号验证失败或权限不足",
            Self::Invalid(s) | Self::Rejected(s) | Self::Unknown(s) => s,
        }
    }
}

#[derive(Serialize, Clone, Copy)]
pub struct Field {
    pub key: &'static str,
    pub label: &'static str,
    pub secret: bool,
    pub optional: bool,
    pub choices: &'static [(&'static str, &'static str)],
}

impl Field {
    pub const fn text(key: &'static str, label: &'static str) -> Self {
        Self {
            key,
            label,
            secret: false,
            optional: false,
            choices: &[],
        }
    }
    pub const fn secret(key: &'static str, label: &'static str) -> Self {
        Self {
            secret: true,
            ..Self::text(key, label)
        }
    }
    pub const fn optional(self) -> Self {
        Self {
            optional: true,
            ..self
        }
    }
    pub const fn select(
        key: &'static str,
        label: &'static str,
        choices: &'static [(&'static str, &'static str)],
    ) -> Self {
        Self {
            choices,
            ..Self::text(key, label)
        }
    }
}

#[derive(Serialize)]
pub struct Spec {
    pub key: &'static str,
    pub name: &'static str,
    pub fields: Vec<Field>,
    /// Types supported for edits. Other records are kept and displayed read-only.
    pub types: &'static [&'static str],
    pub note: &'static str,
    pub min_ttl: u32,
    pub auto_ttl: bool,
    pub status: bool,
    pub remark: bool,
    pub proxy: bool,
    pub weight: bool,
    /// Single record, record set (shared TTL), or entire zone.
    pub scope: &'static str,
}

impl Spec {
    pub fn new(key: &'static str, name: &'static str, fields: Vec<Field>) -> Self {
        Self {
            key,
            name,
            fields,
            types: &["A", "AAAA", "CNAME", "MX", "TXT", "NS"],
            note: "",
            min_ttl: 60,
            auto_ttl: false,
            status: false,
            remark: false,
            proxy: false,
            weight: false,
            scope: "record",
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Zone {
    pub id: String,
    pub name: String,
    pub count: Option<u32>,
}

impl Zone {
    pub fn new(id: impl Into<String>, name: impl AsRef<str>) -> Self {
        Self {
            id: id.into(),
            name: name.as_ref().trim_end_matches('.').to_ascii_lowercase(),
            count: None,
        }
    }
    pub fn fqdn(&self, name: &str) -> String {
        if name == "@" || name.is_empty() {
            self.name.clone()
        } else {
            format!("{name}.{}", self.name)
        }
    }
    pub fn relative(&self, full: &str) -> String {
        let full = full.trim_end_matches('.').to_ascii_lowercase();
        if full == self.name || full.is_empty() {
            return "@".into();
        }
        full.strip_suffix(&format!(".{}", self.name))
            .unwrap_or(&full)
            .to_string()
    }
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Record {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub value: String,
    /// Zero is the provider's automatic TTL.
    pub ttl: u32,
    #[serde(default)]
    pub priority: Option<u16>,
    #[serde(default)]
    pub weight: Option<u32>,
    #[serde(default)]
    pub line: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub proxied: bool,
    #[serde(default)]
    pub remark: String,
    #[serde(default)]
    pub readonly: bool,
    /// Ephemeral provider-specific data from the latest list operation.
    #[serde(skip)]
    pub meta: Value,
}
impl Default for Record {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: "@".into(),
            kind: "A".into(),
            value: String::new(),
            ttl: 600,
            priority: None,
            weight: None,
            line: String::new(),
            enabled: true,
            proxied: false,
            remark: String::new(),
            readonly: false,
            meta: Value::Null,
        }
    }
}
impl Record {
    /// For platforms without opaque IDs. The key must identify a single value.
    pub fn stable_id(&self) -> String {
        crate::auth::digest(
            &serde_json::to_string(&(
                &self.name,
                &self.kind,
                &self.line,
                &self.value,
                self.priority,
            ))
            .unwrap(),
        )
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub id: String,
    pub name: String,
}
impl Line {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Listing {
    pub records: Vec<Record>,
    pub lines: Vec<Line>,
    pub min_ttl: Option<u32>,
    #[serde(skip)]
    pub meta: Value,
}

impl Listing {
    pub fn backend<'a>(&'a self, provider: &'a str) -> &'a str {
        if provider == "dnsmgr" {
            self.meta["type"].as_str().unwrap_or(provider)
        } else {
            provider
        }
    }
}

/// Updates preserve provider IDs and opaque properties from the preflight read.
/// Only one field may change when toggling enabled, even on platforms with a
/// dedicated status endpoint.
#[derive(Clone, Copy, Debug)]
pub enum Change<'a> {
    Create(&'a Record),
    Update {
        before: &'a Record,
        after: &'a Record,
    },
    Delete(&'a Record),
}

#[async_trait]
pub trait Provider: Send + Sync {
    fn spec(&self) -> Spec;
    /// A zone can have stricter rules than the provider, for example on
    /// secondary servers or when a remote control panel delegates writes.
    fn capabilities(&self, listing: &Listing) -> Spec {
        let mut spec = self.spec();
        if listing.meta["locked"] == true || listing.meta["secondary"] == true {
            spec.types = &[];
            spec.note = "此区域由服务商或主服务器管理，仅支持查看。";
        }
        spec
    }
    async fn zones(&self, c: &Client) -> DnsResult<Vec<Zone>>;
    async fn records(&self, c: &Client, z: &Zone) -> DnsResult<Listing>;
    async fn apply(
        &self,
        c: &Client,
        z: &Zone,
        current: &Listing,
        change: Change<'_>,
    ) -> DnsResult<()>;
}
