use crate::input::{Body, safe_link};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

// Message content is untrusted even inside the administrator's console.
// Disable raw HTML and remote images. Retain link text for unsupported schemes.
fn markdown(text: &str) -> String {
    let mut links = Vec::new();
    let parser = Parser::new_ext(text, Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES);
    let events = parser.filter_map(|event| match event {
        Event::Html(s) | Event::InlineHtml(s) => Some(Event::Text(s)),
        Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => None,
        Event::Start(Tag::Link { ref dest_url, .. }) => {
            let ok = safe_link(dest_url);
            links.push(ok);
            ok.then_some(event)
        }
        Event::End(TagEnd::Link) => links.pop().unwrap_or(false).then_some(event),
        _ => Some(event),
    });
    let mut out = String::new();
    html::push_html(&mut out, events);
    out
}

pub fn content(body: &Body) -> String {
    let mut html = String::new();
    if !body.summary().is_empty() {
        html.push_str(&format!(
            "<p>{}</p>",
            escape(&body.description).replace('\n', "<br>")
        ));
    }
    html.push_str(&match body.render_mode.as_str() {
        "markdown" => markdown(&body.content),
        "code" => format!("<pre><code>{}</code></pre>", escape(&body.content)),
        _ => format!("<p>{}</p>", escape(&body.content).replace('\n', "<br>")),
    });
    if !body.url.is_empty() && safe_link(&body.url) {
        html.push_str(&format!(
            "<p><a rel=\"noreferrer noopener\" href=\"{}\">查看原文</a></p>",
            escape(&body.url)
        ));
    }
    html
}

pub fn page(body: &Body, site: &crate::store::SiteInfo) -> String {
    let name = escape(&site.name);
    let logo = if site.logo.is_empty() {
        "/gateway.svg"
    } else {
        &site.logo
    };
    let title = if body.title.is_empty() {
        "消息详情".to_string()
    } else {
        escape(&body.title)
    };
    let html = content(body);
    format!(
        r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="robots" content="noindex,nofollow"><title>{title} · {name}</title>
<link rel="icon" href="{logo}">
<style>body{{margin:0 auto;padding:36px 20px;max-width:760px;overflow-wrap:anywhere;font:16px/1.7 -apple-system,BlinkMacSystemFont,"PingFang SC",sans-serif;color:#1c2024}}header{{padding-left:34px;background:url("{logo}") no-repeat left center/26px 26px;font-weight:600}}h1{{font-size:26px}}pre,code{{background:#f5f6f8;border-radius:6px}}pre{{overflow:auto;padding:16px}}table{{display:block;overflow-x:auto;border-collapse:collapse}}th,td{{padding:5px 10px;border:1px solid #ddd}}blockquote{{border-left:3px solid #ddd;margin-left:0;padding-left:16px}}a{{color:#125bd4}}</style></head><body><header>{name}</header><main><h1>{title}</h1>{html}</main></body></html>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_executable_markup_or_remote_images() {
        let out = markdown(
            "**正常** <script>alert(1)</script>\n\n[坏链接](javascript:alert) [安全](https://example.com) ![alt](https://example.com/track)",
        );
        assert!(
            out.contains("<strong>正常</strong>") && out.contains("href=\"https://example.com\"")
        );
        assert!(
            !out.contains("<script")
                && !out.contains("javascript:")
                && !out.contains("<img")
                && !out.contains("track")
        );
    }
}
