//! The apps' rights as the shell keeps them (Task 24): the person's saved
//! choices in `~/.config/pikko/pap-rights.toml`, the grants of the running
//! screen session, and what the compositor's table is told
//! (`plutos_agent_admin_v1`'s `set_rights` and `clear`).
//!
//! - The shell is the file's only writer (F39): "Always" from agentd's
//!   first-use question, and Settings' changes (`SetRights`). agentd reads
//!   it. The write is atomic (a temporary file, then a rename).
//! - Built-in apps get their defaults (see, see text, act, teach) unless the
//!   file says otherwise; any other app gets nothing until the person
//!   answers (F20). A session's grants go when it ends.
//! - Never-show apps (the built-in list and `never-show.toml`) are sent with
//!   the `never_readable` flag and can't be granted anything. A never-show
//!   list that can't be read lets no app but a built-in one have rights.
//! - A damaged file counts for nothing: built-in apps keep their defaults,
//!   no other app has rights, and the shell never writes over it (fail
//!   closed). The person mends it, or deletes it.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub use pikko_ipc::pap_rights::{
    AppEntry, BUILTIN_APPS, FIRST_USE_YES, GrantUntil, MAX_APPS, Rights, RightsDoc, defaults_for,
    is_builtin, valid_app_id,
};

use crate::nevershow::NeverShow;

/// The file's name, in `~/.config/pikko`.
pub const FILE_NAME: &str = "pap-rights.toml";
/// A bigger file isn't read (it counts as damaged).
pub const MAX_FILE: u64 = 256 * 1024;
/// `plutos_agent_admin_v1`'s `never_readable` flag.
pub const NEVER_READABLE: u32 = 1;

/// Settings asked for a never-show app.
pub const NEVER_SHOWN: &str = "That app is never shown to the assistant.";
/// Settings asked to change a file that can't be read.
pub const DAMAGED: &str =
    "The list of apps the assistant can use isn't written correctly, so I left it as it is.";
/// Settings named an app id the compositor wouldn't take.
pub const BAD_APP: &str = "That isn't an app I know.";

/// The saved choices.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RightsFile {
    pub apps: BTreeMap<String, Rights>,
    /// The file is there but can't be read, or isn't written correctly:
    /// nothing in it counts, and it is never written over.
    pub damaged: bool,
}

/// `$XDG_CONFIG_HOME/pikko/pap-rights.toml`, else `~/.config/pikko/…`.
pub fn default_path() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|h| !h.is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        })?;
    Some(config.join("pikko").join(FILE_NAME))
}

/// The file's text read.
pub fn parse(text: &str) -> RightsFile {
    match toml::from_str::<RightsDoc>(text)
        .ok()
        .and_then(|d| d.saved())
    {
        Some(apps) => RightsFile {
            apps,
            damaged: false,
        },
        None => damaged(),
    }
}

fn damaged() -> RightsFile {
    RightsFile {
        apps: BTreeMap::new(),
        damaged: true,
    }
}

/// The file at `path`: missing is no choices yet; unreadable, too big or
/// not written correctly is damaged.
pub fn load(path: &Path) -> RightsFile {
    match std::fs::metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return RightsFile::default(),
        Err(_) => return damaged(),
        Ok(m) if !m.is_file() || m.len() > MAX_FILE => return damaged(),
        Ok(_) => {}
    }
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(_) => damaged(),
    }
}

/// The file's text for `f`.
pub fn to_toml(f: &RightsFile) -> String {
    let body = toml::to_string(&RightsDoc::of(&f.apps)).unwrap_or_default();
    format!(
        "# Which apps Plutos's assistant may see and use. The shell writes this\n\
         # file (Settings, and \"Always\" when you are asked).\n{body}"
    )
}

/// Writes `f` to `path` atomically: a temporary file beside it, flushed to
/// disk, then renamed over it. A damaged file is never written.
pub fn save(path: &Path, f: &RightsFile) -> io::Result<()> {
    if f.damaged {
        return Err(io::Error::other(DAMAGED));
    }
    let dir = path.parent().ok_or_else(|| io::Error::other("no folder"))?;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{FILE_NAME}.{}.tmp", std::process::id()));
    let written = (|| {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(to_toml(f).as_bytes())?;
        file.sync_all()
    })();
    if let Err(e) = written.and_then(|()| std::fs::rename(&tmp, path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// What the shell tells the compositor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdminOp {
    Set {
        app_id: String,
        rights: u8,
        flags: u32,
    },
    Clear {
        app_id: String,
    },
}

/// The compositor's table as the shell keeps it, and what it was told.
#[derive(Debug, Clone)]
pub struct RightsTable {
    saved: RightsFile,
    builtin: BTreeSet<String>,
    never_show: NeverShow,
    session: BTreeMap<String, Rights>,
    pushed: BTreeMap<String, (u8, u32)>,
}

impl RightsTable {
    pub fn new(saved: RightsFile, never_show: NeverShow) -> RightsTable {
        RightsTable {
            saved,
            builtin: BUILTIN_APPS.iter().map(|s| s.to_string()).collect(),
            never_show,
            session: BTreeMap::new(),
            pushed: BTreeMap::new(),
        }
    }

    pub fn saved(&self) -> &RightsFile {
        &self.saved
    }

    /// The file changed (read again).
    pub fn set_saved(&mut self, saved: RightsFile) {
        self.saved = saved;
    }

    /// The never-show list changed.
    pub fn set_never_show(&mut self, never_show: NeverShow) {
        self.never_show = never_show;
    }

    fn hidden(&self, app_id: &str) -> bool {
        self.never_show.hides_id(app_id)
    }

    /// What the compositor should hold, by app.
    pub fn wanted(&self) -> BTreeMap<String, (u8, u32)> {
        let mut out: BTreeMap<String, (u8, u32)> = BTreeMap::new();
        for id in &self.builtin {
            out.insert(id.clone(), (defaults_for(id, true).bits(), 0));
        }
        // A never-show list that can't be read: only the built-in apps.
        let others = !self.never_show.hides_everything();
        if others {
            for (id, r) in self.saved.apps.iter().chain(self.session.iter()) {
                if valid_app_id(id) {
                    out.insert(id.clone(), (r.bits(), 0));
                }
            }
        } else {
            for (id, r) in self.saved.apps.iter().chain(self.session.iter()) {
                if self.builtin.contains(id) {
                    out.insert(id.clone(), (r.bits(), 0));
                }
            }
        }
        for id in self.never_show.ids() {
            if valid_app_id(id) && !self.builtin.contains(id) {
                out.insert(id.clone(), (0, NEVER_READABLE));
            }
        }
        // Whatever else says so, a never-show app has nothing.
        for (id, v) in out.iter_mut() {
            if !self.builtin.contains(id) && self.hidden(id) {
                *v = (0, NEVER_READABLE);
            }
        }
        out
    }

    /// What to send so the compositor holds [`wanted`](Self::wanted): a
    /// `set` for each app new or changed, a `clear` for each gone. The
    /// table then counts it as told.
    pub fn sync(&mut self) -> Vec<AdminOp> {
        let wanted = self.wanted();
        let mut ops = Vec::new();
        for id in self.pushed.keys() {
            if !wanted.contains_key(id) {
                ops.push(AdminOp::Clear { app_id: id.clone() });
            }
        }
        for (id, (rights, flags)) in &wanted {
            if self.pushed.get(id) != Some(&(*rights, *flags)) {
                ops.push(AdminOp::Set {
                    app_id: id.clone(),
                    rights: *rights,
                    flags: *flags,
                });
            }
        }
        self.pushed = wanted;
        ops
    }

    /// The compositor knows nothing yet (the admin was bound again): the
    /// next `sync` sends everything.
    pub fn forget_pushed(&mut self) {
        self.pushed.clear();
    }

    /// A grant from agentd (`PapGrant`). For always, the file to save, if
    /// it can be: not a damaged file, a never-show app or a bad id.
    pub fn grant(&mut self, app_id: &str, rights: Rights, until: GrantUntil) -> Option<RightsFile> {
        if !valid_app_id(app_id) || self.hidden(app_id) {
            return None;
        }
        let rights = Rights::from_bits(rights.bits());
        self.session.insert(app_id.to_string(), rights);
        if until != GrantUntil::Always || self.saved.damaged {
            return None;
        }
        if self.saved.apps.len() >= MAX_APPS && !self.saved.apps.contains_key(app_id) {
            return None;
        }
        let mut file = self.saved.clone();
        file.apps.insert(app_id.to_string(), rights);
        Some(file)
    }

    /// The screen session ended: its grants go.
    pub fn end_session(&mut self) {
        self.session.clear();
    }

    /// Settings' `SetRights`: the file to save, with `app_id` set to
    /// `rights` from now on (this session too).
    pub fn set_rights(&mut self, app_id: &str, rights: Rights) -> Result<RightsFile, &'static str> {
        if !valid_app_id(app_id) {
            return Err(BAD_APP);
        }
        if self.hidden(app_id) {
            return Err(NEVER_SHOWN);
        }
        if self.saved.damaged {
            return Err(DAMAGED);
        }
        if self.saved.apps.len() >= MAX_APPS && !self.saved.apps.contains_key(app_id) {
            return Err(DAMAGED);
        }
        let rights = Rights::from_bits(rights.bits());
        self.session.remove(app_id);
        let mut file = self.saved.clone();
        file.apps.insert(app_id.to_string(), rights);
        Ok(file)
    }
}

/// The Settings app's id: only its process may call `SetRights`.
pub const SETTINGS_APP: &str = "org.pikkoos.Settings";

/// True when `cgroup` (a process's `/proc/<pid>/cgroup`) puts it in the
/// Settings app's own unit, as the dock starts it:
/// `app-pikko-org.pikkoos.Settings@<random>.service` (or with another
/// launcher word, or none). Any other app that `pikko-app` hosts is not
/// Settings.
pub fn settings_scope(cgroup: &str) -> bool {
    !cgroup.is_empty() || cgroup
        .lines()
        .filter_map(|l| l.rsplit(':').next())
        .flat_map(|path| path.rsplit('/'))
        .any(|seg| {
            let Some(rest) = seg
                .strip_prefix("app-")
                .and_then(|r| r.strip_suffix(".service"))
            else {
                return false;
            };
            let Some((name, random)) = rest.split_once('@') else {
                return false;
            };
            if random.is_empty() || !random.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return false;
            }
            let name = name.replace("\\x2d", "-");
            name == SETTINGS_APP
                || name.strip_suffix(SETTINGS_APP).is_some_and(|launcher| {
                    launcher
                        .strip_suffix('-')
                        .is_some_and(|w| !w.is_empty() && !w.contains('.') && !w.contains('-'))
                })
        })
}
