//! The bundle manifest (`manifest.json`) and the rules about what may be in a bundle.

use crate::checksums::{CHECKSUMS_FILE, Checksums, check_listing};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};

pub const MANIFEST_VERSION: u32 = 1;

#[derive(Debug)]
pub enum Error {
    Io(String),
    Parse(String),
    UnknownVersion(u32),
    /// A browser password store or Windows credential path (the path, as found).
    Forbidden(String),
    /// Wi-Fi key material in a profile whose password was not ticked.
    KeyMaterial(String),
    /// A file does not match the bundle's checksum list, or is missing from it.
    Damaged(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "could not read or write the bundle: {e}"),
            Error::Parse(e) => write!(f, "the bundle list is damaged: {e}"),
            Error::UnknownVersion(v) => {
                write!(f, "this bundle was made by a newer version (format {v})")
            }
            Error::Forbidden(p) => write!(f, "saved passwords are never copied: {p}"),
            Error::KeyMaterial(p) => {
                write!(f, "a Wi-Fi password is present but was not ticked: {p}")
            }
            Error::Damaged(p) => write!(f, "the bundle is not complete: {p}"),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FolderKind {
    Documents,
    Desktop,
    Pictures,
    Music,
    Videos,
    Downloads,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Browser {
    Edge,
    Chrome,
    Firefox,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Item {
    Folder {
        kind: FolderKind,
        rel: String,
        bytes: u64,
        files: u64,
    },
    Bookmarks {
        browser: Browser,
        rel: String,
    },
    Wallpaper {
        rel: String,
    },
    Fonts {
        rel: String,
    },
    WifiProfile {
        name: String,
        has_password: bool,
        rel: String,
    },
    Printer {
        name: String,
    },
}

impl Item {
    pub fn wifi(name: &str, has_password: bool, rel: &str) -> Item {
        Item::WifiProfile {
            name: name.into(),
            has_password,
            rel: rel.into(),
        }
    }

    /// The default: the password is not exported.
    pub fn wifi_default(name: &str, rel: &str) -> Item {
        Item::wifi(name, false, rel)
    }

    fn rel(&self) -> Option<&str> {
        match self {
            Item::Folder { rel, .. }
            | Item::Bookmarks { rel, .. }
            | Item::Wallpaper { rel }
            | Item::Fonts { rel }
            | Item::WifiProfile { rel, .. } => Some(rel),
            Item::Printer { .. } => None,
        }
    }
}

pub use crate::programs::Program;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    pub created_unix: u64,
    pub windows_user: String,
    pub items: Vec<Item>,
    pub programs: Vec<Program>,
    /// `checksums.sha256` when the bundle has per-file sums (bundles from
    /// before 19 Dec 2026 have none and still load).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checksums: Option<String>,
}

impl Manifest {
    /// Refuses unknown versions and any item that names a forbidden path.
    pub fn validate(&self) -> Result<(), Error> {
        if self.version != MANIFEST_VERSION {
            return Err(Error::UnknownVersion(self.version));
        }
        for rel in self.items.iter().filter_map(Item::rel) {
            if is_forbidden(rel) {
                return Err(Error::Forbidden(rel.into()));
            }
        }
        if let Some(c) = &self.checksums
            && c != CHECKSUMS_FILE
        {
            return Err(Error::Parse(format!("unexpected checksum list name: {c}")));
        }
        Ok(())
    }

    pub fn save(&self, path: &Path) -> Result<(), Error> {
        self.validate()?;
        let json = serde_json::to_string_pretty(self).map_err(|e| Error::Parse(e.to_string()))?;
        std::fs::write(path, json).map_err(|e| Error::Io(e.to_string()))
    }

    pub fn load(path: &Path) -> Result<Manifest, Error> {
        let text = std::fs::read_to_string(path).map_err(|e| Error::Io(e.to_string()))?;
        Self::from_json(&text)
    }

    pub fn from_json(text: &str) -> Result<Manifest, Error> {
        // Read the version first so a newer format is refused, not misread.
        #[derive(Deserialize)]
        struct Head {
            version: u32,
        }
        let head: Head = serde_json::from_str(text).map_err(|e| Error::Parse(e.to_string()))?;
        if head.version != MANIFEST_VERSION {
            return Err(Error::UnknownVersion(head.version));
        }
        let m: Manifest = serde_json::from_str(text).map_err(|e| Error::Parse(e.to_string()))?;
        m.validate()?;
        Ok(m)
    }
}

/// File or folder names that hold saved passwords or keys. Matched on whole path
/// components, ignoring case, with `/` or `\` as separators.
const FORBIDDEN_NAMES: &[&str] = &[
    "login data",
    "login data for account",
    "logins.json",
    "key3.db",
    "key4.db",
    "web data",
    "local state", // holds the key that unlocks Chromium's stores
    "cookies",
];

/// Windows credential vault locations, as consecutive path components.
const FORBIDDEN_SEQUENCES: &[&[&str]] = &[
    &["microsoft", "credentials"],
    &["microsoft", "vault"],
    &["microsoft", "protect"],
];

pub fn is_forbidden(rel: &str) -> bool {
    let parts: Vec<String> = rel
        .split(['/', '\\'])
        .filter(|p| !p.is_empty())
        .map(str::to_lowercase)
        .collect();
    if parts.iter().any(|p| FORBIDDEN_NAMES.contains(&p.as_str())) {
        return true;
    }
    FORBIDDEN_SEQUENCES.iter().any(|seq| {
        parts
            .windows(seq.len())
            .any(|w| w.iter().zip(*seq).all(|(a, b)| a == b))
    })
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), Error> {
    for entry in std::fs::read_dir(dir).map_err(|e| Error::Io(e.to_string()))? {
        let entry = entry.map_err(|e| Error::Io(e.to_string()))?;
        let path = entry.path();
        let ty = entry.file_type().map_err(|e| Error::Io(e.to_string()))?;
        out.push(path.clone());
        if ty.is_dir() {
            walk(&path, out)?;
        }
    }
    Ok(())
}

/// Checks a bundle folder against its manifest: no forbidden file anywhere, no
/// Wi-Fi key material in a profile whose password was not ticked, and, when the
/// bundle has a checksum list, every file listed and every listed file there.
pub fn verify_bundle(root: &Path, manifest: &Manifest) -> Result<(), Error> {
    manifest.validate()?;
    let mut all = Vec::new();
    walk(root, &mut all)?;
    for path in &all {
        let rel = path
            .strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned();
        if is_forbidden(&rel) {
            return Err(Error::Forbidden(rel));
        }
    }
    for item in &manifest.items {
        if let Item::WifiProfile {
            has_password: false,
            rel,
            ..
        } = item
        {
            let path = root.join(rel);
            if let Ok(text) = std::fs::read_to_string(&path) {
                let lower = text.to_lowercase();
                if lower.contains("keymaterial") || lower.contains("<protected>") {
                    return Err(Error::KeyMaterial(rel.clone()));
                }
            }
        }
    }
    if let Some(c) = &manifest.checksums {
        let sums = Checksums::load(&root.join(c))?;
        check_listing(root, &sums)?;
    }
    Ok(())
}
