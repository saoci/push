use super::{Channel, Delivery, Message, accepted, target, transport, validate};
use crate::input::safe_link;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Default)]
struct Text {
    plain: String,
    units: usize,
    spans: Vec<(&'static str, usize, usize, Option<String>)>,
}
impl Text {
    fn push(&mut self, s: &str) {
        self.plain.push_str(s);
        self.units += s.encode_utf16().count()
    }
    fn parse(m: &Message) -> Self {
        let mut t = Self::default();
        if m.render_mode == "raw" {
            t.push(&m.text());
            return t;
        }
        if !m.title.is_empty() {
            t.push(&m.title);
            t.spans.push(("bold", 0, t.units, None));
            t.push("\n")
        }
        if !m.summary().is_empty() {
            t.push(&m.description);
            t.push("\n\n")
        }
        if m.render_mode == "code" {
            let start = t.units;
            t.push(&m.content);
            t.spans.push(("pre", start, t.units, None));
        } else {
            let mut open = Vec::new();
            for event in Parser::new_ext(&m.content, Options::ENABLE_STRIKETHROUGH) {
                match event {
                    Event::Start(tag) => {
                        let kind = match tag {
                            Tag::Strong | Tag::Heading { .. } => Some(("bold", None)),
                            Tag::Emphasis => Some(("italic", None)),
                            Tag::Strikethrough => Some(("strikethrough", None)),
                            Tag::CodeBlock(_) => Some(("pre", None)),
                            Tag::Link { dest_url, .. } if safe_link(&dest_url) => {
                                Some(("text_link", Some(dest_url.to_string())))
                            }
                            Tag::Item => {
                                t.push("• ");
                                None
                            }
                            _ => None,
                        };
                        open.push((kind, t.units));
                    }
                    Event::End(tag) => {
                        if let Some((Some((kind, url)), start)) = open.pop() {
                            t.spans.push((kind, start, t.units, url));
                        }
                        if matches!(tag, TagEnd::Paragraph | TagEnd::Item | TagEnd::Heading(_)) {
                            t.push("\n")
                        }
                    }
                    Event::Text(s) | Event::Html(s) | Event::InlineHtml(s) => t.push(&s),
                    Event::Code(s) => {
                        let start = t.units;
                        t.push(&s);
                        t.spans.push(("code", start, t.units, None));
                    }
                    Event::SoftBreak | Event::HardBreak | Event::Rule => t.push("\n"),
                    _ => (),
                }
            }
        }
        if !m.url.is_empty() {
            t.push("\n");
            t.push(&m.url)
        }
        t.plain.truncate(t.plain.trim_end().len());
        if t.plain.is_empty() {
            t.push(&m.content)
        }
        t
    }
}

// Telegram uses UTF-16 offsets even though the wire format is UTF-8.
pub(super) fn payloads(ch: &Channel, m: &Message) -> Vec<Value> {
    let Text {
        plain, mut spans, ..
    } = Text::parse(m);
    spans.sort_by_key(|s| (s.1, std::cmp::Reverse(s.2)));
    let mut result = Vec::new();
    let (mut start, mut base, mut offset) = (0, 0, 0);
    let mut append = |s: &str, from: usize, end: usize| {
        let mut body = json!({"chat_id":target(ch,m),"text":s});
        let mut entities = Vec::new();
        for (kind, a, b, url) in &spans {
            let (left, right) = ((*a).max(from), (*b).min(end));
            if right <= left {
                continue;
            }
            let mut entity = json!({"type":kind,"offset":left-from,"length":right-left});
            if let Some(url) = url {
                entity["url"] = json!(url)
            }
            entities.push(entity);
        }
        if !entities.is_empty() {
            body["entities"] = json!(entities)
        }
        result.push(body)
    };
    for (byte, c) in plain.char_indices() {
        if offset - base + c.len_utf16() > 4096 {
            append(&plain[start..byte], base, offset);
            start = byte;
            base = offset;
        }
        offset += c.len_utf16();
    }
    if start < plain.len() {
        append(&plain[start..], base, offset)
    }
    result
}

pub async fn send(ch: &Channel, m: &Message) -> Delivery<()> {
    let url = transport::url(&format!(
        "https://api.telegram.org/bot{}/sendMessage",
        ch.secret
    ))?;
    let client = transport::client(&url, false).await?;
    for (i, part) in payloads(ch, m).into_iter().enumerate() {
        let response = transport::read(client.post(url.clone()).json(&part), true)
            .await
            .and_then(|reply| accepted("telegram", &reply));
        match response {
            Ok(()) => (),
            Err(_) if i > 0 => {
                return Err(super::Failure::Partial(format!(
                    "前 {i} 段已发送，后续分段未确认，请勿整条重发"
                )));
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

pub async fn chats(token: &str) -> Delivery<BTreeMap<String, String>> {
    if !validate::telegram_token(token) || token.len() > 2048 {
        return Err("Bot Token 无效".into());
    }
    let url = transport::url(&format!(
        "https://api.telegram.org/bot{token}/getUpdates?limit=20&timeout=0"
    ))?;
    let reply = transport::get(url).await?;
    let mut chats = BTreeMap::new();
    for item in reply["result"].as_array().ok_or("请检查机器人配置")? {
        for key in [
            "message",
            "channel_post",
            "my_chat_member",
            "edited_message",
            "edited_channel_post",
        ] {
            let chat = &item[key]["chat"];
            if let Some(id) = chat["id"].as_i64() {
                let name = chat["title"]
                    .as_str()
                    .or_else(|| chat["username"].as_str())
                    .or_else(|| chat["first_name"].as_str())
                    .unwrap_or("会话");
                chats.insert(id.to_string(), name.to_string());
            }
        }
    }
    Ok(chats)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_offsets_survive_splitting() {
        let mut msg = Message::default();
        msg.body.render_mode = "markdown".into();
        let data = format!("{}😃中文", "a".repeat(4095));
        msg.body.content = format!("**{data}** [链接](https://example.org)");
        let parts = payloads(&Channel::default(), &msg);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0]["entities"][0]["length"], 4095);
        assert_eq!(parts[1]["text"], "😃中文 链接");
        assert_eq!(parts[1]["entities"][0]["length"], 4);
        assert_eq!(parts[1]["entities"][1]["offset"], 5);
        assert_eq!(parts[1]["entities"][1]["url"], "https://example.org");
    }
}
