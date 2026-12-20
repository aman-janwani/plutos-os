//! Search engines (D4): a fixed list, chosen once at first run. DuckDuckGo
//! comes first and is preselected as the engine that doesn't track. Nothing is
//! fetched from an engine while a person types.

use std::io;
use std::path::Path;

/// One engine. `url` holds `{words}` where the search goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchEngine {
    pub id: &'static str,
    pub name: &'static str,
    pub url: &'static str,
}

/// The engines offered at first run, in the order shown.
pub const ENGINES: &[SearchEngine] = &[
    SearchEngine {
        id: "duckduckgo",
        name: "DuckDuckGo",
        url: "https://duckduckgo.com/?q={words}",
    },
    SearchEngine {
        id: "startpage",
        name: "Startpage",
        url: "https://www.startpage.com/do/search?q={words}",
    },
    SearchEngine {
        id: "brave",
        name: "Brave Search",
        url: "https://search.brave.com/search?q={words}",
    },
    SearchEngine {
        id: "ecosia",
        name: "Ecosia",
        url: "https://www.ecosia.org/search?q={words}",
    },
    SearchEngine {
        id: "google",
        name: "Google",
        url: "https://www.google.com/search?q={words}",
    },
    SearchEngine {
        id: "bing",
        name: "Bing",
        url: "https://www.bing.com/search?q={words}",
    },
];

/// The engine preselected at first run (and used until one is chosen).
pub const DEFAULT_ENGINE: &str = "duckduckgo";

/// An engine by id.
pub fn engine(id: &str) -> Option<&'static SearchEngine> {
    ENGINES.iter().find(|e| e.id == id)
}

/// The default engine.
pub fn default_engine() -> &'static SearchEngine {
    engine(DEFAULT_ENGINE).expect("the default engine is listed")
}

/// The address that searches `engine` for `words` (form-encoded).
pub fn search_url(engine: &SearchEngine, words: &str) -> String {
    let q: String = url::form_urlencoded::byte_serialize(words.as_bytes()).collect();
    engine.url.replacen("{words}", &q, 1)
}

/// The engine chosen at first run, kept in `<profile>/search-engine`; `None`
/// before the choice (or for an id no longer listed).
pub fn read_choice(path: &Path) -> Option<&'static SearchEngine> {
    let id = std::fs::read_to_string(path).ok()?;
    engine(id.trim())
}

/// Keeps the choice. Only a listed id is kept.
pub fn write_choice(path: &Path, id: &str) -> io::Result<()> {
    let e = engine(id)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "unknown search engine"))?;
    crate::session::write_atomically(path, e.id.as_bytes())
}
