//! Small text helpers shared by history and bookmarks.

/// The longest address kept in history or bookmarks, in bytes.
pub(crate) const MAX_URL_BYTES: usize = 4096;
/// The longest title kept, in characters.
pub(crate) const MAX_TITLE_CHARS: usize = 300;

/// Only web pages are kept: `http` and `https`.
pub(crate) fn is_web(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://")) && url.len() <= MAX_URL_BYTES
}

/// A title cut to [`MAX_TITLE_CHARS`], with control characters dropped.
pub(crate) fn clean_title(title: &str) -> String {
    title
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_TITLE_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

/// `text` as a SQLite `LIKE` pattern that matches it anywhere, read as plain
/// text (`%`, `_` and `\` lose their meaning). Use with `ESCAPE '\'`.
pub(crate) fn like_anywhere(text: &str) -> String {
    let mut p = String::with_capacity(text.len() + 2);
    p.push('%');
    for c in text.chars() {
        if matches!(c, '%' | '_' | '\\') {
            p.push('\\');
        }
        p.push(c);
    }
    p.push('%');
    p
}

/// How well `url` and `title` match the typed `text` (lower case): 0 is best.
/// A host that starts with it, then a title word that starts with it, then
/// anywhere.
pub(crate) fn rank(text: &str, url: &str, title: &str) -> u8 {
    let bare = url
        .split_once("://")
        .map_or(url, |(_, rest)| rest)
        .trim_start_matches("www.")
        .to_lowercase();
    if bare.starts_with(text) {
        return 0;
    }
    let title = title.to_lowercase();
    if title.starts_with(text) || title.split_whitespace().any(|w| w.starts_with(text)) {
        return 1;
    }
    2
}
