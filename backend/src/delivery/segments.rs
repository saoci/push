//! Short messages preserve the native renderer. If a provider would reject
//! or silently truncate one, split its source as plain text instead of
//! sending broken Markdown entities, fences, or a truncated card.
use super::{Channel, Delivery, Message, apps, bots};
use crate::input::Body;
use std::borrow::Cow;

// Bark adds APNs fields on the server and Go's JSON encoder additionally
// escapes HTML characters. Reserve 512 bytes for its notification envelope.
const BARK_FIELDS: usize = 4096 - 512;
fn bark_size(title: &str, body: &str, link: &str) -> usize {
    let fields = serde_json::json!({"title":title,"body":body,"url":link}).to_string();
    let extra = fields
        .chars()
        .map(|c| match c {
            '&' | '<' | '>' => 5,
            '\u{2028}' | '\u{2029}' => 3,
            _ => 0,
        })
        .sum::<usize>();
    fields.len() + extra
}

// Whole-request limits include escaping, mentions, recipients, and signatures.
// A conservative timestamp width keeps the check valid across clock rollovers.
fn fits(ch: &Channel, m: &Message) -> Delivery<bool> {
    Ok(match ch.kind.as_str() {
        "bark" => bark_size(&m.title, &m.summary_and_content(), m.link()) <= BARK_FIELDS,
        "discord" => bots::discord(m)["content"]
            .as_str()
            .is_some_and(|s| s.encode_utf16().count() <= 2000),
        "wecom" if m.render_mode != "raw" => bots::wecom(m)["markdown"]["content"]
            .as_str()
            .is_some_and(|s| s.len() <= 4096),
        "wecom" => m.text().len() <= 2048,
        "wecom_app" if ch.config.client == "wechat" && !m.link().is_empty() => {
            m.subject().chars().count() <= 128
                && m.summary_and_content().chars().count() <= 512
                && m.link().len() <= 2048
        }
        "wecom_app" if ch.config.client != "wechat" && m.render_mode != "raw" => {
            m.markdown().len() <= 2048
        }
        "wecom_app" => m.text().len() <= 2048,
        "feishu" | "dingtalk" => bots::request(ch, m, u128::MAX)?.1.to_string().len() <= 20_000,
        "feishu_app" => {
            let limit = if m.render_mode == "raw" {
                150_000
            } else {
                30_000
            };
            apps::request(ch, m, "")?.1.to_string().len() <= limit
        }
        _ => true,
    })
}

fn source(ch: &Channel, m: &Message) -> (String, Vec<usize>, Body) {
    let mut first = Body::default();
    let mut source = m.text();
    let card = ch.kind == "wecom_app" && ch.config.client == "wechat";
    if ch.kind == "bark" && bark_size(&m.title, "", m.link()) + 6 <= BARK_FIELDS {
        // Preserve a clickable URL when there is also room for the largest
        // single escaped character. Otherwise keep the URL in the text.
        first.title = m.title.clone();
        first.url = m.link().to_owned();
        source = m.summary_and_content();
    } else if (card || ch.kind == "bark") && m.url.is_empty() && !m.link().is_empty() {
        source.push('\n');
        source.push_str(m.link());
    }
    let escape = ch.kind == "discord" && m.render_mode != "raw";
    let mut text = String::with_capacity(source.len());
    let mut offsets = vec![0];
    for c in source.chars() {
        // Discord always interprets Markdown. Never split an escape sequence.
        if escape && "\\*_~|>#[]\x60".contains(c) {
            text.push('\\');
        }
        text.push(c);
        offsets.push(text.len());
    }
    (text, offsets, first)
}

// Build and validate every segment before any I/O. Binary search the longest
// fitting boundary using the same JSON encoders that will send the request.
pub(super) fn split<'a>(ch: &Channel, m: &'a Message) -> Delivery<Vec<Cow<'a, Message>>> {
    if fits(ch, m)? {
        return Ok(vec![Cow::Borrowed(m)]);
    }
    let (source, offsets, mut first) = source(ch, m);
    let mut parts = vec![];
    let mut start = 0;
    let last = offsets.len() - 1;
    while start < last {
        let mut part = Message {
            body: Body {
                render_mode: "raw".into(),
                // Application recipients are delivery addresses. Bot mentions
                // are notifications and belong only in the first part.
                to: if start == 0 || matches!(ch.kind.as_str(), "wecom_app" | "feishu_app") {
                    m.to.clone()
                } else {
                    String::new()
                },
                ..std::mem::take(&mut first)
            },
            ..Default::default()
        };
        let (mut end, mut upper) = (start, last);
        while end < upper {
            let mid = end + (upper - end).div_ceil(2);
            part.body.content = source[offsets[start]..offsets[mid]].to_owned();
            if fits(ch, &part)? {
                end = mid;
            } else {
                upper = mid - 1;
            }
        }
        if end == start {
            return Err("接收人配置占满消息长度，请减少提醒人数".into());
        }
        if end < last {
            let lower = start + (end - start).div_ceil(2);
            if let Some(i) = (lower..=end)
                .rev()
                .find(|&i| source.as_bytes()[offsets[i] - 1] == b'\n')
            {
                end = i;
            }
        }
        part.body.content = source[offsets[start]..offsets[end]].to_owned();
        parts.push(Cow::Owned(part));
        start = end;
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(kind: &str) -> Channel {
        Channel {
            kind: kind.into(),
            secret: "https://example.org/hook".into(),
            ..Default::default()
        }
    }

    fn message(content: &str, mode: &str) -> Message {
        Message {
            body: Body {
                render_mode: mode.into(),
                content: content.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn join(parts: &[Cow<'_, Message>]) -> String {
        parts.iter().map(|m| m.content.as_str()).collect()
    }

    #[test]
    fn wecom_uses_utf8_and_keeps_the_whole_text_with_only_one_mention() {
        let ch = channel("wecom");
        let data = format!("{}😃中文", "a".repeat(2047));
        let mut m = message(&data, "raw");
        m.body.to = "A|B".into();
        let parts = split(&ch, &m).unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[1].content, "😃中文");
        assert_eq!(join(&parts), data);
        assert_eq!(bots::wecom(&parts[0])["text"]["mentioned_list"][0], "A");
        assert!(bots::wecom(&parts[1])["text"]["mentioned_list"].is_null());

        let mut m = message(&"a".repeat(4096), "markdown");
        assert!(matches!(split(&ch, &m).unwrap()[0], Cow::Borrowed(_)));
        m.body.to = "@all".into();
        let parts = split(&ch, &m).unwrap();
        assert_eq!(parts.len(), 2);
        assert!(
            parts
                .iter()
                .all(|p| p.render_mode == "raw" && p.content.len() <= 2048)
        );
        assert_eq!(join(&parts), m.text());
    }

    #[test]
    fn app_continuations_keep_recipients_and_oversize_card_keeps_the_share_link() {
        let mut ch = channel("wecom_app");
        ch.config.agent_id = "1".into();
        let mut m = message(&"中".repeat(2000), "markdown");
        m.body.to = "a|b".into();
        m.body.title = "构建".into();
        m.body.description = "失败".into();
        let parts = split(&ch, &m).unwrap();
        assert_eq!(join(&parts), m.text());
        assert!(parts.len() > 1);
        for part in parts {
            let (_, body) = apps::request(&ch, &part, "unused").unwrap();
            assert_eq!(body["touser"], "a|b");
            assert_eq!(body["msgtype"], "text");
            assert!(body["text"]["content"].as_str().unwrap().len() <= 2048);
        }
        ch.config.client = "wechat".into();
        m.share_url = Some("https://example.org/share".into());
        let parts = split(&ch, &m).unwrap();
        assert_eq!(
            join(&parts),
            format!("{}\nhttps://example.org/share", m.text())
        );
        for part in parts {
            let (_, body) = apps::request(&ch, &part, "unused").unwrap();
            assert_eq!(body["msgtype"], "text");
        }
        m.body.description.clear();
        m.body.content = "中".repeat(512);
        assert!(matches!(split(&ch, &m).unwrap()[0], Cow::Borrowed(_)));
        m.body.content.push('中');
        assert!(matches!(split(&ch, &m).unwrap()[0], Cow::Owned(_)));
    }

    #[test]
    fn signed_json_includes_escaped_bytes_and_only_the_first_part_notifies() {
        let mut m = message(&"雨🎉\\\"\n".repeat(2200), "code");
        m.body.to = "@all".into();
        m.body.title = "title".into();
        m.body.url = "https://example.org/".into();
        for kind in ["feishu", "dingtalk"] {
            let mut ch = channel(kind);
            ch.signing_key = "key".into();
            let parts = split(&ch, &m).unwrap();
            assert_eq!(join(&parts), m.text());
            assert!(parts.len() > 1);
            for (i, part) in parts.iter().enumerate() {
                let body = bots::request(&ch, part, 1700000000123).unwrap().1;
                assert!(body.to_string().len() <= 20_000);
                if kind == "feishu" {
                    assert_eq!(body["msg_type"], "text");
                    assert_eq!(
                        body["content"]["text"].as_str().unwrap().contains("<at "),
                        i == 0
                    );
                    assert!(body["sign"].is_string());
                } else {
                    assert_eq!(body["msgtype"], "text");
                    assert_eq!(body.get("at").is_some(), i == 0);
                }
            }
        }
    }

    #[test]
    fn feishu_app_preserves_target_when_card_exceeds_limit() {
        let ch = channel("feishu_app");
        let mut m = message(&"文".repeat(11000), "markdown");
        m.body.to = "chat_id:abc".into();
        let parts = split(&ch, &m).unwrap();
        assert_eq!(parts.len(), 1);
        assert_eq!(join(&parts), m.text());
        let (_, body) = apps::request(&ch, &parts[0], "unused").unwrap();
        assert_eq!(body["msg_type"], "text");
        assert_eq!(body["receive_id"], "abc");
        assert!(body.to_string().len() <= 150_000);
    }

    #[test]
    fn discord_counts_mentions_and_emoji_and_keeps_escape_pairs_together() {
        let ch = channel("discord");
        let mut m = message(&format!("{}😃尾", "x".repeat(1989)), "raw");
        m.body.to = "@all".into();
        let parts = split(&ch, &m).unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[1].content, "😃尾");
        assert_eq!(join(&parts), m.text());
        assert_eq!(
            bots::discord(&parts[0])["allowed_mentions"]["parse"][0],
            "everyone"
        );
        assert_eq!(
            bots::discord(&parts[1])["allowed_mentions"]["parse"],
            serde_json::json!([])
        );
        m.body.content = format!("{}{}", "a".repeat(1989), "*中".repeat(2000));
        m.body.render_mode = "markdown".into();
        let parts = split(&ch, &m).unwrap();
        assert_eq!(parts[1].content.chars().next(), Some('\\'));
        assert_eq!(join(&parts).replace("\\*", "*"), m.text());
        for p in parts {
            let body = bots::discord(&p);
            assert!(body["content"].as_str().unwrap().encode_utf16().count() <= 2000);
            assert!(!p.content.ends_with('\\'));
        }
    }

    #[test]
    fn bark_accounts_for_html_escaping_and_preserves_the_clickable_link_once() {
        let ch = channel("bark");
        let mut m = message(&"<>&".repeat(240), "raw");
        m.body.title = "构建".into();
        m.share_url = Some("https://example.org/link".into());
        let parts = split(&ch, &m).unwrap();
        assert!(parts.len() > 1);
        assert_eq!(join(&parts), m.content);
        assert_eq!(parts[0].title, m.title);
        assert_eq!(parts[0].link(), m.link());
        for part in &parts[1..] {
            assert!(part.title.is_empty() && part.link().is_empty());
        }
        m.body.url = format!("https://example.org/?{}", "&".repeat(1000));
        let parts = split(&ch, &m).unwrap();
        assert_eq!(join(&parts), m.text());
    }

    #[test]
    fn webhook_and_template_payloads_remain_single_requests() {
        let m = message(&"文".repeat(12000), "markdown");
        for kind in [
            "webhook",
            "wechat_test",
            "websocket",
            "onebot",
            "smtp",
            "inbox",
        ] {
            let parts = split(&channel(kind), &m).unwrap();
            assert_eq!(parts.len(), 1);
            assert!(matches!(parts[0], Cow::Borrowed(_)));
        }
    }
}
