use super::{Channel, Delivery, Message, target, transport};
use crate::render;
use lettre::{
    Address, AsyncSmtpTransport, AsyncTransport, Tokio1Executor,
    message::{Mailbox, MultiPart, SinglePart},
    transport::smtp::{
        authentication::Credentials,
        client::{Tls, TlsParameters},
    },
};
use std::time::Duration;

fn mailbox(s: &str) -> Delivery<Mailbox> {
    let email = s.parse::<Address>().map_err(|_| "邮箱地址格式有误")?;
    Ok(Mailbox::new(None, email))
}

pub async fn send(ch: &Channel, m: &Message, local: bool) -> Delivery<()> {
    let cfg = &ch.config;
    let mut builder = lettre::Message::builder()
        .from(mailbox(&cfg.from)?)
        .subject(m.subject().replace(['\r', '\n'], " "));
    for addr in target(ch, m).split('|') {
        builder = builder.to(mailbox(addr)?);
    }
    let mut text = m.summary_and_content();
    if !m.url.is_empty() {
        text.push_str(&format!("\n{}", m.url));
    }
    let email = if m.render_mode == "raw" {
        builder.singlepart(SinglePart::plain(text))
    } else {
        builder.multipart(MultiPart::alternative_plain_html(
            text,
            render::content(&m.body),
        ))
    }
    .map_err(|_| "邮件格式有误")?;

    let addresses = transport::addresses(&cfg.server, cfg.port, local).await?;
    let addr = addresses.first().ok_or("SMTP 服务地址无效")?.ip();
    let tls = match cfg.tls.as_str() {
        "tls" | "starttls" => {
            let params =
                TlsParameters::new_rustls(cfg.server.clone()).map_err(|_| "SMTP TLS 设置有误")?;
            if cfg.tls == "tls" {
                Tls::Wrapper(params)
            } else {
                Tls::Required(params)
            }
        }
        "plain"
            if local && addr.is_loopback() && cfg.username.is_empty() && ch.secret.is_empty() =>
        {
            Tls::None
        }
        _ => return Err("SMTP 需要 TLS，明文仅支持本机匿名中继".into()),
    };
    // Connect to the checked IP, retaining the original hostname for TLS verification.
    let mut smtp = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(addr.to_string())
        .port(cfg.port)
        .tls(tls)
        .timeout(Some(Duration::from_secs(12)));
    if !cfg.username.is_empty() {
        smtp = smtp.credentials(Credentials::new(cfg.username.clone(), ch.secret.clone()));
    }
    smtp.build().send(email).await.map_err(|e| {
        if e.is_transient() || e.is_permanent() {
            super::Failure::from("邮件被拒绝，请检查 SMTP 设置和收件地址")
        } else {
            super::Failure::Unknown("邮件投递未确认，请核对 SMTP 服务记录".into())
        }
    })?;
    Ok(())
}
