//! Shared helpers for adapters. Response fields use different numeric and
//! string representations even between API versions of the same vendor.
mod cloud;
mod hosted;
mod platform;

use super::Client;
use super::transport::{json_response, send};
use super::types::*;
use async_trait::async_trait;
use ring::{digest, hmac};
use serde_json::{Value, json};
use std::sync::OnceLock;

pub fn providers() -> &'static [Box<dyn Provider>] {
    static REGISTRY: OnceLock<Vec<Box<dyn Provider>>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        let mut out = Vec::with_capacity(23);
        cloud::register(&mut out);
        hosted::register(&mut out);
        platform::register(&mut out);
        out
    })
}

pub fn provider(key: &str) -> DnsResult<&'static dyn Provider> {
    providers()
        .iter()
        .find(|p| p.spec().key == key)
        .map(Box::as_ref)
        .ok_or(DnsError::Invalid("未知的 DNS 服务商"))
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}
fn number(v: &Value) -> Option<u32> {
    match v {
        Value::String(s) => s.parse().ok(),
        Value::Number(n) => n.as_u64().and_then(|i| i.try_into().ok()),
        _ => None,
    }
}

/// RFC 3986 encoding for a path component or signed query parameter.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(char::from(b));
        } else {
            use std::fmt::Write;
            write!(out, "%{b:02X}").unwrap();
        }
    }
    out
}

fn sha256(s: impl AsRef<[u8]>) -> String {
    hex::encode(digest::digest(&digest::SHA256, s.as_ref()))
}
fn hmac256(key: impl AsRef<[u8]>, data: impl AsRef<[u8]>) -> Vec<u8> {
    hmac::sign(
        &hmac::Key::new(hmac::HMAC_SHA256, key.as_ref()),
        data.as_ref(),
    )
    .as_ref()
    .to_vec()
}
fn utc() -> chrono::DateTime<chrono::Utc> {
    std::time::SystemTime::now().into()
}
