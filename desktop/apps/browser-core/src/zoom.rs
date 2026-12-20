//! Zoom per site (Task 45d): each origin keeps its own level, in
//! `<profile>/sites.sqlite` (shared with the site permissions). A site at
//! 100% has no row.

use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, params};

use crate::Origin;

pub const MIN_ZOOM: f64 = 0.3;
pub const MAX_ZOOM: f64 = 3.0;

/// The levels the menu's "Zoom in" and "Zoom out" step through.
const STEPS: [f64; 15] = [
    0.3, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.25, 2.5, 3.0,
];

/// A level inside 0.3 to 3.0; anything that isn't a number is 100%.
pub fn clamp(level: f64) -> f64 {
    if level.is_finite() {
        level.clamp(MIN_ZOOM, MAX_ZOOM)
    } else {
        1.0
    }
}

/// The next step up (`dir > 0`) or down (`dir < 0`) from `level`.
pub fn step(level: f64, dir: i8) -> f64 {
    let level = clamp(level);
    const NEAR: f64 = 1e-6;
    if dir > 0 {
        STEPS
            .iter()
            .copied()
            .find(|s| *s > level + NEAR)
            .unwrap_or(MAX_ZOOM)
    } else if dir < 0 {
        STEPS
            .iter()
            .rev()
            .copied()
            .find(|s| *s < level - NEAR)
            .unwrap_or(MIN_ZOOM)
    } else {
        level
    }
}

/// Opens `sites.sqlite` with the tables both stores use.
pub(crate) fn open_sites(path: &Path) -> rusqlite::Result<Connection> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(2))?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS zoom (
             origin TEXT PRIMARY KEY NOT NULL,
             level REAL NOT NULL
         );
         CREATE TABLE IF NOT EXISTS permissions (
             origin TEXT NOT NULL,
             kind TEXT NOT NULL,
             allow INTEGER NOT NULL,
             PRIMARY KEY (origin, kind)
         );",
    )?;
    Ok(db)
}

pub struct ZoomStore {
    db: Connection,
}

impl ZoomStore {
    pub fn open(path: &Path) -> rusqlite::Result<ZoomStore> {
        Ok(ZoomStore {
            db: open_sites(path)?,
        })
    }

    /// The site's level; 1.0 when it has none (or the file can't be read).
    pub fn get(&self, origin: &Origin) -> f64 {
        self.db
            .query_row(
                "SELECT level FROM zoom WHERE origin = ?1",
                params![origin.to_string()],
                |r| r.get::<_, f64>(0),
            )
            .optional()
            .ok()
            .flatten()
            .map_or(1.0, clamp)
    }

    /// Keeps `level` (clamped to 0.3-3.0) for the site; 100% forgets it.
    pub fn set(&self, origin: &Origin, level: f64) -> rusqlite::Result<()> {
        let level = clamp(level);
        if (level - 1.0).abs() < 1e-9 {
            self.db.execute(
                "DELETE FROM zoom WHERE origin = ?1",
                params![origin.to_string()],
            )?;
        } else {
            self.db.execute(
                "INSERT INTO zoom (origin, level) VALUES (?1, ?2)
                 ON CONFLICT(origin) DO UPDATE SET level = excluded.level",
                params![origin.to_string(), level],
            )?;
        }
        Ok(())
    }
}
