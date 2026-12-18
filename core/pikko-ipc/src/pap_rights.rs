//! The rights an app gives Plutos's assistant over its windows (the Plutos
//! Agent Protocol's "Permissions per app"), as the shell, agentd and the
//! compositor share them.
//!
//! | Right | Built-in apps | Other apps |
//! |---|---|---|
//! | see | on | ask on first use |
//! | see text | on | ask on first use |
//! | act | asks first, by tier | ask on first use |
//! | pixels | off | off |
//! | teach | on | on |
//!
//! - The bits are `plutos_agent_v1`'s rights enum.
//! - The person's saved choices live in `~/.config/pikko/pap-rights.toml`,
//!   `[apps."<id>"] see = true …` ([`RightsDoc`]). The shell is the file's
//!   only writer; agentd reads it.
//! - An app is named by its identity: the desktop id of the unit it runs in
//!   (`app-pikko-<id>@<n>.service`), a Flatpak or Snap id.

use std::collections::BTreeMap;
use std::ops::BitOr;

use serde::{Deserialize, Serialize};

/// A set of rights (a bitmask of `plutos_agent_v1`'s rights enum).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Rights(pub u8);

impl Rights {
    pub const NONE: Rights = Rights(0);
    /// The tree may be read: roles, labels, states, bounds.
    pub const SEE: Rights = Rights(1);
    /// Values (the text of fields and documents) may be read.
    pub const SEE_TEXT: Rights = Rights(2);
    /// Actions may be run and input sent.
    pub const ACT: Rights = Rights(4);
    /// The window may be captured (the pixel fallback).
    pub const PIXELS: Rights = Rights(8);
    /// Teaching marks may be drawn over it.
    pub const TEACH: Rights = Rights(16);
    /// Every bit the protocol has.
    pub const ALL: Rights = Rights(31);

    /// `bits` with the bits the protocol doesn't have dropped.
    pub const fn from_bits(bits: u8) -> Rights {
        Rights(bits & Rights::ALL.0)
    }

    pub const fn bits(self) -> u8 {
        self.0
    }

    /// True when every bit of `other` is set.
    pub const fn contains(self, other: Rights) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn union(self, other: Rights) -> Rights {
        Rights(self.0 | other.0)
    }

    pub const fn without(self, other: Rights) -> Rights {
        Rights(self.0 & !other.0)
    }
}

impl BitOr for Rights {
    type Output = Rights;
    fn bitor(self, other: Rights) -> Rights {
        self.union(other)
    }
}

/// What a yes to an app's first-use question gives it: see, see text and
/// act (each risky step still asks first, by tier), with teach, which
/// every app has anyway. Pixels stays off.
pub const FIRST_USE_YES: Rights = Rights(1 | 2 | 4 | 16);

/// What a no to the first-use question leaves an app: teach only, as before.
pub const FIRST_USE_NO: Rights = Rights::TEACH;

/// How long a grant lasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantUntil {
    /// Until the screen session ends.
    Session,
    /// Saved in `pap-rights.toml`.
    Always,
}

/// Plutos's built-in apps, by desktop id: the `.desktop` entries with
/// `X-Pikko-Builtin=true` (desktop/apps/data; a test in the shell's logic
/// crate keeps the two the same).
pub const BUILTIN_APPS: &[&str] = &[
    "org.pikkoos.AppStore",
    "org.pikkoos.Calculator",
    "org.pikkoos.Camera",
    "org.pikkoos.Docs",
    "org.pikkoos.Files",
    "org.pikkoos.Music",
    "org.pikkoos.Notes",
    "org.pikkoos.Office",
    "org.pikkoos.Photos",
    "org.pikkoos.Settings",
    "org.pikkoos.Sheets",
    "org.pikkoos.Slides",
    "org.pikkoos.Terminal",
    "org.pikkoos.Viewer",
];

/// True for one of [`BUILTIN_APPS`] (exactly, as the unit names it).
pub fn is_builtin(app_id: &str) -> bool {
    BUILTIN_APPS.contains(&app_id)
}

/// An app's rights before the person has said anything about it. A
/// built-in app may be seen, read and used (each risky step asks first, by
/// tier), never captured; any other app only gets teaching marks until the
/// person answers its first-use question (F20).
pub fn defaults_for(app_id: &str, builtin: bool) -> Rights {
    let _ = app_id;
    if builtin {
        Rights::SEE | Rights::SEE_TEXT | Rights::ACT | Rights::TEACH
    } else {
        Rights::TEACH
    }
}

/// The longest app id the compositor keeps.
pub const MAX_APP_ID: usize = 255;
/// The most apps the compositor's table holds.
pub const MAX_APPS: usize = 1024;

/// An app id the compositor would take: not empty, at most
/// [`MAX_APP_ID`] bytes, no control characters or spaces.
pub fn valid_app_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_APP_ID && !id.chars().any(|c| c.is_control() || c == ' ')
}

/// One app's line in `pap-rights.toml`. A right left out is off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppEntry {
    pub see: bool,
    pub see_text: bool,
    pub act: bool,
    pub pixels: bool,
    pub teach: bool,
}

impl AppEntry {
    pub fn rights(&self) -> Rights {
        let bit = |on: bool, r: Rights| if on { r } else { Rights::NONE };
        bit(self.see, Rights::SEE)
            | bit(self.see_text, Rights::SEE_TEXT)
            | bit(self.act, Rights::ACT)
            | bit(self.pixels, Rights::PIXELS)
            | bit(self.teach, Rights::TEACH)
    }

    pub fn of(r: Rights) -> AppEntry {
        AppEntry {
            see: r.contains(Rights::SEE),
            see_text: r.contains(Rights::SEE_TEXT),
            act: r.contains(Rights::ACT),
            pixels: r.contains(Rights::PIXELS),
            teach: r.contains(Rights::TEACH),
        }
    }
}

/// `pap-rights.toml` as written: `[apps."<id>"] see = true …`. Anything
/// else in the file (a misspelt right, a table it doesn't know) makes it
/// damaged.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RightsDoc {
    pub apps: BTreeMap<String, AppEntry>,
}

impl RightsDoc {
    /// The saved rights by app, or None when the file is damaged: an app id
    /// the compositor wouldn't take, or more apps than it holds. A damaged
    /// file counts for nothing (fail closed): built-in apps keep their
    /// defaults and every other app has no rights.
    pub fn saved(&self) -> Option<BTreeMap<String, Rights>> {
        if self.apps.len() > MAX_APPS || self.apps.keys().any(|id| !valid_app_id(id)) {
            return None;
        }
        Some(
            self.apps
                .iter()
                .map(|(id, e)| (id.clone(), e.rights()))
                .collect(),
        )
    }

    pub fn of(saved: &BTreeMap<String, Rights>) -> RightsDoc {
        RightsDoc {
            apps: saved
                .iter()
                .map(|(id, r)| (id.clone(), AppEntry::of(*r)))
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bits_are_the_protocols() {
        assert_eq!(Rights::SEE.bits(), 1);
        assert_eq!(Rights::SEE_TEXT.bits(), 2);
        assert_eq!(Rights::ACT.bits(), 4);
        assert_eq!(Rights::PIXELS.bits(), 8);
        assert_eq!(Rights::TEACH.bits(), 16);
        assert_eq!(Rights::from_bits(0xff), Rights::ALL);
        assert_eq!(FIRST_USE_YES.bits(), 23);
    }

    #[test]
    fn an_entry_round_trips() {
        for bits in 0..32u8 {
            let r = Rights(bits);
            assert_eq!(AppEntry::of(r).rights(), r);
        }
    }

    #[test]
    fn bad_ids_make_the_file_damaged() {
        let mut doc = RightsDoc::default();
        doc.apps
            .insert("org.example.Mail".into(), AppEntry::default());
        assert!(doc.saved().is_some());
        for bad in ["", "two words", "tab\there", &"x".repeat(256)] {
            let mut d = doc.clone();
            d.apps.insert(bad.to_string(), AppEntry::default());
            assert_eq!(d.saved(), None, "{bad:?}");
        }
    }
}
