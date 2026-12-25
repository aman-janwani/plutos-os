//! A mail, read: its headers, its plain text, and its HTML made safe to
//! show. Pictures from the internet never load: their addresses are taken
//! out and counted. Links keep only their words and a number; the page
//! shows the real address before anything opens it.

use std::borrow::Cow;
use std::sync::{Arc, Mutex};

use mail_parser::{Address, MessageParser, MimeHeaders, PartType};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// One mail in a folder's list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../ui/gen/")]
pub struct MailSummary {
    pub uid: u32,
    /// The sender's name, or their address when there is no name.
    pub from: String,
    pub from_address: String,
    pub subject: String,
    /// Seconds since 1970 (UTC); 0 when the mail has no date.
    #[ts(type = "number")]
    pub date: i64,
    pub seen: bool,
}

/// An attachment's name and size. Saving them comes in a later slice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../ui/gen/")]
pub struct MailAttachment {
    pub name: String,
    #[ts(type = "number")]
    pub size: u64,
}

/// One mail, as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../ui/gen/")]
pub struct MailMessage {
    pub uid: u32,
    pub subject: String,
    pub from: String,
    pub from_address: String,
    /// "Name <address>" or the address, one a person.
    pub to: Vec<String>,
    pub cc: Vec<String>,
    #[ts(type = "number")]
    pub date: i64,
    /// The mail's own Message-ID, for a reply.
    pub message_id: Option<String>,
    /// The plain text part, when the mail has one.
    pub text: Option<String>,
    /// The HTML part, cleaned: no scripts, styles, forms or frames; links
    /// as `#mail-link-<n>`; pictures without their addresses.
    pub html: Option<String>,
    /// The real address of each link in `html`, by its number.
    pub links: Vec<String>,
    /// How many pictures from the internet were taken out.
    pub remote_pictures: u32,
    pub attachments: Vec<MailAttachment>,
}

/// The longest text shown (characters); the rest is cut with a note.
const MAX_TEXT: usize = 500_000;
/// At most this many links are kept.
const MAX_LINKS: usize = 500;

fn first(a: Option<&Address<'_>>) -> (String, String) {
    let Some(addr) = a.and_then(|a| a.first()) else {
        return (String::new(), String::new());
    };
    let address = addr.address().unwrap_or_default().to_owned();
    let name = addr
        .name()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| address.clone());
    (clean_line(&name, 200), clean_line(&address, 254))
}

fn people(a: Option<&Address<'_>>) -> Vec<String> {
    let Some(a) = a else { return Vec::new() };
    a.iter()
        .take(100)
        .map(|p| match (p.name().map(str::trim).filter(|n| !n.is_empty()), p.address()) {
            (Some(n), Some(ad)) => format!("{} <{}>", clean_line(n, 200), clean_line(ad, 254)),
            (None, Some(ad)) => clean_line(ad, 254),
            (Some(n), None) => clean_line(n, 200),
            (None, None) => String::new(),
        })
        .filter(|s| !s.is_empty())
        .collect()
}

/// One line of header text: no control or direction characters, at most
/// `max` characters.
pub fn clean_line(s: &str, max: usize) -> String {
    s.chars()
        .filter(|c| !c.is_control() && !matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'))
        .take(max)
        .collect()
}

fn cut(text: Cow<'_, str>) -> String {
    if text.chars().count() <= MAX_TEXT {
        return text.into_owned();
    }
    let mut s: String = text.chars().take(MAX_TEXT).collect();
    s.push_str("\n\n[The rest of this mail is too long to show.]");
    s
}

/// The summary of a mail from its header (and flags from the server).
pub fn summary(uid: u32, header: &[u8], seen: bool) -> MailSummary {
    let parsed = MessageParser::default().parse(header);
    let (from, from_address) = first(parsed.as_ref().and_then(|m| m.from()));
    MailSummary {
        uid,
        from,
        from_address,
        subject: parsed
            .as_ref()
            .and_then(|m| m.subject())
            .map(|s| clean_line(s, 400))
            .unwrap_or_default(),
        date: parsed
            .as_ref()
            .and_then(|m| m.date())
            .map(|d| d.to_timestamp())
            .unwrap_or(0),
        seen,
    }
}

/// Reads a whole mail.
pub fn read(uid: u32, raw: &[u8]) -> Option<MailMessage> {
    let m = MessageParser::default().parse(raw)?;
    let (from, from_address) = first(m.from());
    // Only parts that really are text or HTML: the parser makes up one from
    // the other when a mail has just one.
    let part_text = |ids: &[u32], html: bool| {
        ids.iter().find_map(|&i| match &m.part(i)?.body {
            PartType::Html(t) if html => Some(t.clone()),
            PartType::Text(t) if !html => Some(t.clone()),
            _ => None,
        })
    };
    let text = part_text(&m.text_body, false).map(cut);
    let (html, links, remote_pictures) = match part_text(&m.html_body, true) {
        Some(h) => {
            let c = clean_html(&h);
            (Some(c.html), c.links, c.remote_pictures)
        }
        None => (None, Vec::new(), 0),
    };
    let attachments = m
        .attachments()
        .take(100)
        .map(|p| MailAttachment {
            name: clean_line(p.attachment_name().unwrap_or("Unnamed attachment"), 200),
            size: p.contents().len() as u64,
        })
        .collect();
    Some(MailMessage {
        uid,
        subject: m.subject().map(|s| clean_line(s, 400)).unwrap_or_default(),
        from,
        from_address,
        to: people(m.to()),
        cc: people(m.cc()),
        date: m.date().map(|d| d.to_timestamp()).unwrap_or(0),
        message_id: m.message_id().map(|s| clean_line(s, 400)),
        text,
        html,
        links,
        remote_pictures,
        attachments,
    })
}

/// HTML made safe to put in the page.
pub struct Cleaned {
    pub html: String,
    pub links: Vec<String>,
    pub remote_pictures: u32,
}

#[derive(Default)]
struct Found {
    links: Vec<String>,
    remote: u32,
}

fn is_remote(value: &str) -> bool {
    let v = value.trim_start().to_ascii_lowercase();
    v.starts_with("http:") || v.starts_with("https:") || v.starts_with("//") || v.starts_with("ftp:")
}

/// Cleans a mail's HTML with ammonia's defaults (no scripts, styles,
/// forms, frames, event handlers or `style` attributes), then:
/// - a picture's `src` and `srcset` are dropped; the ones from the internet
///   are counted;
/// - a link to `http`, `https` or `mailto` becomes `#mail-link-<n>`, its
///   address kept in `links`; any other link loses its address;
/// - `<a>` gets `rel="noopener noreferrer"`.
pub fn clean_html(html: &str) -> Cleaned {
    let found = Arc::new(Mutex::new(Found::default()));
    let f = Arc::clone(&found);
    let mut b = ammonia::Builder::default();
    b.url_schemes(["http", "https", "mailto"].into_iter().collect())
        .attribute_filter(move |element, attribute, value| {
            let mut f = f.lock().unwrap();
            match (element, attribute) {
                ("img", "src" | "srcset") => {
                    if is_remote(value) {
                        f.remote += 1;
                    }
                    None
                }
                ("a", "href") => {
                    let v = value.trim();
                    let lower = v.to_ascii_lowercase();
                    let ok = lower.starts_with("https://")
                        || lower.starts_with("http://")
                        || lower.starts_with("mailto:");
                    if !ok || f.links.len() >= MAX_LINKS {
                        return None;
                    }
                    f.links.push(v.chars().filter(|c| !c.is_control()).take(2000).collect());
                    Some(Cow::Owned(format!("#mail-link-{}", f.links.len() - 1)))
                }
                (_, "href" | "src" | "cite" | "background" | "poster") => None,
                _ => Some(Cow::Borrowed(value)),
            }
        });
    let html = b.clean(html).to_string();
    let found = std::mem::take(&mut *found.lock().unwrap());
    Cleaned {
        html,
        links: found.links,
        remote_pictures: found.remote,
    }
}

/// A folder's name from IMAP's modified UTF-7 (RFC 3501 5.1.3): `&...-`
/// runs are UTF-16 in base64 with `,` for `/`; `&-` is `&`. A name that
/// isn't valid is shown as it came.
pub fn decode_folder_name(raw: &str) -> String {
    fn b64(c: u8) -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b',' => 63,
            _ => return None,
        } as u32)
    }
    let mut out = String::new();
    let mut rest = raw;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('-') else {
            return raw.to_owned();
        };
        let run = &after[..end];
        if run.is_empty() {
            out.push('&');
        } else {
            let (mut bits, mut n, mut units) = (0u32, 0u32, Vec::new());
            for c in run.bytes() {
                let Some(v) = b64(c) else {
                    return raw.to_owned();
                };
                bits = (bits << 6) | v;
                n += 6;
                if n >= 16 {
                    n -= 16;
                    units.push(((bits >> n) & 0xFFFF) as u16);
                }
            }
            match String::from_utf16(&units) {
                Ok(s) => out.push_str(&s),
                Err(_) => return raw.to_owned(),
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    clean_line(&out, 200)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_in_modified_utf7() {
        assert_eq!(decode_folder_name("INBOX"), "INBOX");
        assert_eq!(decode_folder_name("Caf&AOk-"), "Café");
        assert_eq!(decode_folder_name("Tom &- Jerry"), "Tom & Jerry");
        assert_eq!(decode_folder_name("&ZeVnLIqe-"), "日本語");
        assert_eq!(decode_folder_name("Bad &*-"), "Bad &*-");
    }

    #[test]
    fn scripts_styles_and_forms_go() {
        let c = clean_html(
            r#"<p onclick="x()" style="color:red">Hi<script>alert(1)</script></p><style>p{}</style><form action="https://e.example/"><input name=a></form><iframe src="https://e.example/"></iframe>"#,
        );
        assert_eq!(c.html, "<p>Hi</p>");
        assert_eq!(c.remote_pictures, 0);
    }

    #[test]
    fn pictures_from_the_internet_are_counted_and_never_kept() {
        let c = clean_html(
            r#"<img src="https://t.example/open.gif?u=1" alt="Logo"><img srcset="http://t.example/a.png 2x"><img src="cid:part1"><img src="data:image/png;base64,AA==">"#,
        );
        assert_eq!(c.remote_pictures, 2);
        assert!(!c.html.contains("t.example"), "{}", c.html);
        assert!(!c.html.contains("src"), "{}", c.html);
        assert!(c.html.contains(r#"alt="Logo""#), "{}", c.html);
    }

    #[test]
    fn links_keep_their_words_and_a_number() {
        let c = clean_html(
            r#"<a href="https://bank.example.net/s?id=1" title="t">See your statement</a> <a href="javascript:alert(1)">bad</a> <a href="mailto:rosa@example.org">Rosa</a> <a href="file:///etc/passwd">f</a>"#,
        );
        assert_eq!(c.links, ["https://bank.example.net/s?id=1", "mailto:rosa@example.org"]);
        assert!(c.html.contains(r##"href="#mail-link-0""##), "{}", c.html);
        assert!(c.html.contains(r##"href="#mail-link-1""##), "{}", c.html);
        assert!(!c.html.contains("javascript"), "{}", c.html);
        assert!(!c.html.contains("file:"), "{}", c.html);
        assert!(c.html.contains(r#"rel="noopener noreferrer""#), "{}", c.html);
    }

    #[test]
    fn a_plain_mail_has_no_made_up_html() {
        let raw = b"From: Rosa Marin <rosa@example.org>\r\nTo: asha@example.org\r\nSubject: Saturday\r\nDate: Thu, 24 Dec 2026 18:05:00 +0000\r\nMessage-ID: <1@example.org>\r\n\r\nHi Asha,\r\n\r\nSaturday works.\r\n";
        let m = read(7, raw).unwrap();
        assert_eq!((m.from.as_str(), m.from_address.as_str()), ("Rosa Marin", "rosa@example.org"));
        assert_eq!(m.to, ["asha@example.org"]);
        assert_eq!(m.subject, "Saturday");
        assert_eq!(m.message_id.as_deref(), Some("1@example.org"));
        assert!(m.text.unwrap().contains("Saturday works."));
        assert_eq!(m.html, None);
        assert_eq!(m.date, 1_798_135_500);
    }

    #[test]
    fn an_html_only_mail_has_no_made_up_text() {
        let raw = b"From: news@bank.example.com\r\nSubject: =?utf-8?q?Caf=C3=A9?=\r\nContent-Type: text/html\r\n\r\n<p>Hi<img src=\"https://t.example/p.gif\"></p>";
        let m = read(1, raw).unwrap();
        assert_eq!(m.subject, "Café");
        assert_eq!(m.from, "news@bank.example.com");
        assert_eq!(m.text, None);
        assert_eq!(m.html.as_deref(), Some("<p>Hi<img></p>"));
        assert_eq!(m.remote_pictures, 1);
    }

    #[test]
    fn header_text_loses_control_and_direction_characters() {
        let s = summary(3, b"From: \"Bank\xe2\x80\xae\" <a@b.example>\r\nSubject: Hi\x07 there\r\n\r\n", false);
        assert_eq!(s.from, "Bank");
        assert_eq!(s.subject, "Hi there");
        assert_eq!(s.date, 0);
    }
}
