//! Bookmarks, kept in `<profile>/bookmarks.sqlite`.
//!
//! Stub of Task 45c's `Bookmarks` (the same calls), so 45d's star and list
//! work on its own branch. 45c's file replaces this one when the branches
//! meet.

use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, params};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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

impl Bookmarks {
    pub fn open(path: &Path) -> rusqlite::Result<Bookmarks> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(2))?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS bookmarks (
                 id INTEGER PRIMARY KEY,
                 url TEXT NOT NULL,
                 title TEXT NOT NULL
             );",
        )?;
        Ok(Bookmarks { db })
    }

    pub fn add(&self, url: &str, title: &str) -> BookmarkId {
        let _ = self.db.execute(
            "INSERT INTO bookmarks (url, title) VALUES (?1, ?2)",
            params![url, title],
        );
        BookmarkId(self.db.last_insert_rowid())
    }

    pub fn remove(&self, id: BookmarkId) {
        let _ = self
            .db
            .execute("DELETE FROM bookmarks WHERE id = ?1", params![id.0]);
    }

    /// Every bookmark, oldest first.
    pub fn list(&self) -> Vec<Bookmark> {
        let Ok(mut q) = self
            .db
            .prepare("SELECT id, url, title FROM bookmarks ORDER BY id")
        else {
            return Vec::new();
        };
        q.query_map([], |r| {
            Ok(Bookmark {
                id: BookmarkId(r.get(0)?),
                url: r.get(1)?,
                title: r.get(2)?,
            })
        })
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
    }

    /// Bookmarks whose title or address holds `text`, at most `limit`.
    pub fn matches(&self, text: &str, limit: usize) -> Vec<Bookmark> {
        let text = text.to_lowercase();
        self.list()
            .into_iter()
            .filter(|b| {
                b.title.to_lowercase().contains(&text) || b.url.to_lowercase().contains(&text)
            })
            .take(limit)
            .collect()
    }
}
