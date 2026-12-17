//! Bookmarks, in `<profile>/bookmarks.sqlite`. The store is here; its menu
//! and the star in the address bar arrive in Task 45d.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::history::open_private;
use crate::text::{clean_title, is_web, like_anywhere, rank};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS bookmarks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    url TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL DEFAULT '',
    added_ms INTEGER NOT NULL DEFAULT 0
);
PRAGMA user_version = 1;";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BookmarkId(pub i64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark {
    pub id: BookmarkId,
    pub url: String,
    pub title: String,
}

pub struct Bookmarks {
    db: Connection,
}

/// Only web pages can be bookmarked.
#[derive(Debug)]
struct NotAWebPage;

impl std::fmt::Display for NotAWebPage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("only http and https pages can be bookmarked")
    }
}
impl std::error::Error for NotAWebPage {}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis().min(i64::MAX as u128) as i64)
}

impl Bookmarks {
    pub fn open(path: &Path) -> rusqlite::Result<Bookmarks> {
        Ok(Bookmarks {
            db: open_private(path, SCHEMA)?,
        })
    }

    /// Bookmarks a page. The same address twice is one bookmark (its first
    /// title stays).
    pub fn add(&self, url: &str, title: &str) -> rusqlite::Result<BookmarkId> {
        if !is_web(url) {
            return Err(rusqlite::Error::ToSqlConversionFailure(Box::new(
                NotAWebPage,
            )));
        }
        self.db.execute(
            "INSERT OR IGNORE INTO bookmarks (url, title, added_ms) VALUES (?1, ?2, ?3)",
            params![url, clean_title(title), now_ms()],
        )?;
        self.db
            .query_row(
                "SELECT id FROM bookmarks WHERE url = ?1",
                params![url],
                |r| r.get(0),
            )
            .map(BookmarkId)
    }

    pub fn remove(&self, id: BookmarkId) -> rusqlite::Result<()> {
        self.db
            .execute("DELETE FROM bookmarks WHERE id = ?1", params![id.0])?;
        Ok(())
    }

    /// Every bookmark, oldest first.
    pub fn list(&self) -> Vec<Bookmark> {
        self.query(
            "SELECT id, url, title FROM bookmarks ORDER BY id",
            params![],
        )
    }

    /// The bookmarks whose address or title holds `text` (plain text, any
    /// case), ranked as history is.
    pub fn matches(&self, text: &str, limit: usize) -> Vec<Bookmark> {
        let text = text.trim().to_lowercase();
        if text.is_empty() || limit == 0 {
            return Vec::new();
        }
        let mut out = self.query(
            "SELECT id, url, title FROM bookmarks
             WHERE url LIKE ?1 ESCAPE '\\' OR title LIKE ?1 ESCAPE '\\' ORDER BY id LIMIT 200",
            params![like_anywhere(&text)],
        );
        out.sort_by_key(|b| rank(&text, &b.url, &b.title));
        out.truncate(limit);
        out
    }

    /// One bookmark by address, if there is one (the star in 45d).
    pub fn find(&self, url: &str) -> Option<BookmarkId> {
        self.db
            .query_row(
                "SELECT id FROM bookmarks WHERE url = ?1",
                params![url],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
            .map(BookmarkId)
    }

    fn query(&self, sql: &str, args: impl rusqlite::Params) -> Vec<Bookmark> {
        let Ok(mut stmt) = self.db.prepare_cached(sql) else {
            return Vec::new();
        };
        let rows = stmt.query_map(args, |r| {
            Ok(Bookmark {
                id: BookmarkId(r.get(0)?),
                url: r.get(1)?,
                title: r.get(2)?,
            })
        });
        match rows {
            Ok(rows) => rows.filter_map(Result::ok).collect(),
            Err(_) => Vec::new(),
        }
    }
}
