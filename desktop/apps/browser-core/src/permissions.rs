//! Site permissions (Task 45d): the camera, the microphone, the location and
//! notifications, asked per exact site (scheme, host and port) and kept in
//! `<profile>/sites.sqlite` only when the person ticks "Remember for this
//! site". `https://mail.example.com` is not `https://example.com`, and
//! `http://example.com` is not `https://example.com`.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};

use crate::Origin;
use crate::zoom::open_sites;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Permission {
    Location,
    Notifications,
    Camera,
    Microphone,
}

impl Permission {
    /// The name in the file.
    pub fn key(self) -> &'static str {
        match self {
            Permission::Location => "location",
            Permission::Notifications => "notifications",
            Permission::Camera => "camera",
            Permission::Microphone => "microphone",
        }
    }
}

pub struct Permissions {
    db: Connection,
}

impl Permissions {
    pub fn open(path: &Path) -> rusqlite::Result<Permissions> {
        Ok(Permissions {
            db: open_sites(path)?,
        })
    }

    /// What the person said for this exact site: `None` when they were never
    /// asked, or didn't ask us to remember.
    pub fn get(&self, origin: &Origin, p: Permission) -> Option<bool> {
        self.db
            .query_row(
                "SELECT allow FROM permissions WHERE origin = ?1 AND kind = ?2",
                params![origin.to_string(), p.key()],
                |r| r.get::<_, bool>(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn set(&self, origin: &Origin, p: Permission, allow: bool) -> rusqlite::Result<()> {
        self.db.execute(
            "INSERT INTO permissions (origin, kind, allow) VALUES (?1, ?2, ?3)
             ON CONFLICT(origin, kind) DO UPDATE SET allow = excluded.allow",
            params![origin.to_string(), p.key(), allow],
        )?;
        Ok(())
    }

    /// The site will be asked again.
    pub fn forget(&self, origin: &Origin, p: Permission) -> rusqlite::Result<()> {
        self.db.execute(
            "DELETE FROM permissions WHERE origin = ?1 AND kind = ?2",
            params![origin.to_string(), p.key()],
        )?;
        Ok(())
    }
}

/// How the question names a site: its host (and port) for https, the whole
/// origin for anything else, so a site without TLS shows `http://`.
pub fn site_name(origin: &Origin) -> String {
    if origin.scheme() == "https" {
        match origin.port() {
            Some(p) => format!("{}:{p}", origin.host()),
            None => origin.host().to_owned(),
        }
    } else {
        origin.to_string()
    }
}

/// The permission bar's question: "<site> wants to know your location." /
/// "use your camera" / "use your microphone" / "show notifications" (a
/// request for both the camera and the microphone asks for both at once).
pub fn question(origin: &Origin, asked: &[Permission]) -> String {
    let has = |p| asked.contains(&p);
    let what = if has(Permission::Camera) && has(Permission::Microphone) {
        "use your camera and microphone"
    } else if has(Permission::Camera) {
        "use your camera"
    } else if has(Permission::Microphone) {
        "use your microphone"
    } else if has(Permission::Location) {
        "know your location"
    } else {
        "show notifications"
    };
    format!("{} wants to {what}.", site_name(origin))
}
