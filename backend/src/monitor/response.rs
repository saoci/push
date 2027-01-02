use crate::{Result, delivery::Receipt, invalid};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use x509_cert::{Certificate, der::Decode};

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum ResponseCheck {
    Keyword {
        text: String,
        #[serde(default)]
        negate: bool,
    },
    Json {
        path: String,
        equals: Value,
    },
}

impl ResponseCheck {
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::Keyword { text, .. } => {
                if !(1..=512).contains(&text.chars().count()) {
                    return Err(invalid("关键词应为 1 至 512 个字符"));
                }
                Ok(())
            }
            Self::Json { path, equals } => {
                Receipt::comparison(path, equals).validate().map_err(|_| {
                    invalid(
                        "请填写有效的 JSON 路径，预期值可用布尔值、数字或不超过 128 字节的字符串",
                    )
                })
            }
        }
    }

    // Errors become incident history and notification text. Keep both the
    // configured criteria and any values returned by the endpoint private.
    pub(super) fn check(&self, body: &[u8]) -> std::result::Result<(), &'static str> {
        match self {
            Self::Keyword { text, negate } => {
                let actual = std::str::from_utf8(body).map_err(|_| "响应不是有效的 UTF-8 文本")?;
                if actual.contains(text) == *negate {
                    return Err(if *negate {
                        "响应包含排除的关键词"
                    } else {
                        "响应未包含指定关键词"
                    });
                }
                Ok(())
            }
            Self::Json { path, equals } => {
                let doc = serde_json::from_slice(body).map_err(|_| "响应不是有效的 JSON")?;
                Receipt::comparison(path, equals)
                    .check(&doc)
                    .map_err(|_| "JSON 路径不存在或值与预期不符")
            }
        }
    }
}

pub(super) fn certificate_expiry(der: &[u8]) -> Option<i64> {
    let cert = Certificate::from_der(der).ok()?;
    let expiry = cert.tbs_certificate.validity.not_after.to_unix_duration();
    i64::try_from(expiry.as_secs()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{monitor::probe, store::monitors::Config};
    use axum::{Router, routing::get};
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde_json::json;
    use std::net::Ipv4Addr;

    #[test]
    fn parses_leaf_not_after_and_rejects_truncated_der() {
        // Self-signed localhost certificate, expiring 2028-01-02 04:31:00 UTC.
        let cert = STANDARD
            .decode(concat!(
                "MIIBFjCBvgIJAJUkWmtZkIjmMAoGCCqGSM49BAMCMBQxEjAQBgNVBAMMCWxvY2FsaG9zdDAe",
                "Fw0yNzAxMDIwNDMxMDBaFw0yODAxMDIwNDMxMDBaMBQxEjAQBgNVBAMMCWxvY2FsaG9zdDBZ",
                "MBMGByqGSM49AgEGCCqGSM49AwEHA0IABDbVjHFtvcJ/lJ6liAnR3QKCI/fS/p1N9XhmvWqs",
                "9uTIP2CKL6N/20VV8J7C4kGAEjTNWVLLcA9Ythje/G/QZ4MwCgYIKoZIzj0EAwIDRwAwRAIg",
                "HR78P3InagxpbIdbF2whLR8LZgDVPxyECSz74O0AQjICIFDQzhnZXjNNh8pVFFvqxQBPDPju",
                "PF/v6cE26TBmFUhg"
            ))
            .unwrap();
        assert_eq!(certificate_expiry(&cert), Some(1_830_400_260));
        assert_eq!(certificate_expiry(&cert[..180]), None);
    }

    #[test]
    fn validates_keyword_length_and_json_types_and_paths() {
        for cfg in [
            json!({"kind":"keyword","text":""}),
            json!({"kind":"keyword","text":"好".repeat(513)}),
            json!({"kind":"json","path":"foo..bar","equals":1}),
            json!({"kind":"json","path":"/bad~2path","equals":1}),
            json!({"kind":"json","path":"items.0","equals":"中".repeat(43)}),
            json!({"kind":"json","path":"a","equals":null}),
        ] {
            let rule: ResponseCheck = serde_json::from_value(cfg).unwrap();
            assert!(rule.validate().is_err());
        }
        let valid: ResponseCheck =
            serde_json::from_value(json!({"kind":"keyword","text":"好".repeat(512)})).unwrap();
        valid.validate().unwrap();
        assert!(valid.check(&[0xff]).is_err());
    }

    #[tokio::test]
    async fn loopback_response_checks_are_literal_bounded_and_redacted() {
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let router = Router::new()
            .route(
                "/",
                get(|| async {
                    r#"{"items":[{"code":12345.0}],"a/b":true,"name":"私有Service"}"#
                }),
            )
            .route("/big", get(|| async { "ok".repeat(524289) }))
            .route(
                "/redirect",
                get(|| async { axum::response::Redirect::temporary("/") }),
            );
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        for (path, rule, expected) in [
            ("/", json!({"kind":"keyword","text":"私有Service"}), true),
            ("/", json!({"kind":"keyword","text":"私有service"}), false),
            (
                "/",
                json!({"kind":"keyword","text":"Service","negate":true}),
                false,
            ),
            (
                "/",
                json!({"kind":"keyword","text":"Offline","negate":true}),
                true,
            ),
            (
                "/",
                json!({"kind":"json","path":"items.0.code","equals":12345}),
                true,
            ),
            (
                "/",
                json!({"kind":"json","path":"items.0.code","equals":0}),
                false,
            ),
            (
                "/",
                json!({"kind":"json","path":"/a~1b","equals":true}),
                true,
            ),
            (
                "/",
                json!({"kind":"json","path":"/a~1b","equals":"true"}),
                false,
            ),
            ("/big", json!({"kind":"keyword","text":"ok"}), false),
            (
                "/redirect",
                json!({"kind":"keyword","text":"Service"}),
                false,
            ),
        ] {
            let cfg = Config {
                target: format!("{base}{path}"),
                assertion: Some(serde_json::from_value(rule.clone()).unwrap()),
                ..Default::default()
            };
            cfg.assertion.as_ref().unwrap().validate().unwrap();
            let mut expiry = Some(123);
            let result = probe(&cfg, true, &mut expiry).await;
            assert_eq!(expiry, None);
            assert_eq!(result.is_ok(), expected, "{rule} {result:?}");
            if let Err(err) = result {
                assert!(
                    !err.contains("12345") && !err.contains("私有") && !err.contains("Service")
                );
            }
        }
        server.abort();
    }
}
