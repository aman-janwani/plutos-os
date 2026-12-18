//! USB sticks, cards and other drives, and what the app does when one is
//! pulled out.
//!
//! Only mount points under `/media/$USER` and `/run/media/$USER` become
//! `Roots` drives (a stick the desktop mounted for the person), after links
//! are resolved: a link there that leads elsewhere is not a drive. Network
//! folders (`network.rs`) are added the same way once connected. The list
//! follows the volume monitor, so a stick pulled out drops its tokens, its
//! place in the clipboard or a drag, and fails any copy in progress.

use std::cell::{Cell, RefCell};
use std::path::{Component, Path, PathBuf};
use std::rc::{Rc, Weak};

use async_trait::async_trait;
use gtk4::gio::{self, prelude::*};
use pikko_app_bridge::DriveView;
use pikko_app_bridge::token::TokenTable;

use crate::backend::{AppCtx, AppShared, TokenTarget};

pub const STILL_COPYING: &str = "Something is still being copied.";
pub const DRIVE_REMOVED: &str = "The drive was removed. Nothing was half-copied.";
const CANT_OPEN_DRIVE: &str = "I couldn't open that drive.";
const CANT_EJECT: &str = "I couldn't eject that. Something may still be using it.";
const NOT_A_DRIVE: &str = "That isn't a drive.";

/// The prefix of a token that stands for a drive that isn't open yet.
const DRIVE_PLACE: &str = "drive:";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    /// The system's name for it; never shown to the page.
    pub id: String,
    pub label: String,
    pub mount_point: Option<PathBuf>,
    pub removable: bool,
}

/// Where drives come from. Production wraps `gio::VolumeMonitor` (udisks2
/// through gvfs); tests use a fake, because there is no udisks2 in Docker.
///
/// `mount` and `eject` are async (the trait in the brief had them blocking):
/// GIO has no blocking mount, and waiting on the main thread would freeze the
/// window.
#[async_trait(?Send)]
pub trait DriveSource {
    fn drives(&self) -> Vec<Drive>;
    async fn mount(&self, id: &str) -> Result<PathBuf, String>;
    async fn eject(&self, id: &str) -> Result<(), String>;
    /// Calls `changed` whenever drives come or go (the monitor's
    /// `mount-added` / `mount-removed`). Sources that never change need not.
    fn watch(&self, _changed: Rc<dyn Fn()>) {}
}

/// The folders a drive's mount point must be inside.
#[derive(Debug, Clone)]
pub struct MediaDirs(pub Vec<PathBuf>);

impl MediaDirs {
    pub fn for_user(user: &str) -> MediaDirs {
        MediaDirs(vec![
            PathBuf::from("/media").join(user),
            PathBuf::from("/run/media").join(user),
        ])
    }

    /// Whether `p` is a place under one of the folders (not the folder itself).
    fn holds(&self, p: &Path) -> bool {
        p.is_absolute()
            && !p.components().any(|c| c == Component::ParentDir)
            && self.0.iter().any(|b| p.starts_with(b) && p != b)
    }

    /// `mount_point` with links resolved, when it really is inside.
    fn canonical(&self, mount_point: &Path) -> Option<PathBuf> {
        if !self.holds(mount_point) {
            return None;
        }
        let canon = std::fs::canonicalize(mount_point).ok()?;
        let inside = self.0.iter().any(|b| {
            let real = std::fs::canonicalize(b).unwrap_or_else(|_| b.clone());
            canon != real && canon != *b && (canon.starts_with(b) || canon.starts_with(&real))
        });
        inside.then_some(canon)
    }
}

/// The mount points that become `Roots` drives.
pub fn media_roots(drives: &[Drive], dirs: &MediaDirs) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for d in drives {
        if let Some(c) = d.mount_point.as_deref().and_then(|m| dirs.canonical(m))
            && !out.contains(&c)
        {
            out.push(c);
        }
    }
    out
}

/// A connected network folder.
#[derive(Debug, Clone)]
pub struct Remote {
    pub uri: String,
    pub label: String,
    /// Where gvfs's FUSE mount shows it, links resolved.
    pub path: PathBuf,
}

/// Everything the Files backend knows about drives, shared by its windows.
pub struct Hub {
    source: Rc<dyn DriveSource>,
    dirs: MediaDirs,
    shared: Rc<AppShared>,
    remote: RefCell<Vec<Remote>>,
    /// Every window's tokens, so a removed drive's can be dropped from all.
    tables: RefCell<Vec<Weak<RefCell<TokenTable<TokenTarget>>>>>,
    /// Copies and moves in progress.
    busy: Cell<u32>,
    /// Mount points that went away while the app ran.
    gone: RefCell<Vec<PathBuf>>,
    /// The roots from the last look, to see which went away.
    known: RefCell<Vec<PathBuf>>,
    /// Hears where a drive was that went away.
    removed: Box<dyn Fn(&Path)>,
}

/// Held while something is being copied or moved; a drive can't be ejected
/// meanwhile.
pub struct Busy(Rc<Hub>);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.busy.set(self.0.busy.get().saturating_sub(1));
    }
}

impl Hub {
    pub fn new(
        source: Rc<dyn DriveSource>,
        dirs: MediaDirs,
        shared: Rc<AppShared>,
        removed: Box<dyn Fn(&Path)>,
    ) -> Rc<Hub> {
        let hub = Rc::new(Hub {
            source,
            dirs,
            shared,
            remote: RefCell::new(Vec::new()),
            tables: RefCell::new(Vec::new()),
            busy: Cell::new(0),
            gone: RefCell::new(Vec::new()),
            known: RefCell::new(Vec::new()),
            removed,
        });
        let weak = Rc::downgrade(&hub);
        hub.source.watch(Rc::new(move || {
            if let Some(h) = weak.upgrade() {
                h.refresh();
            }
        }));
        hub.refresh();
        hub
    }

    /// Remembers a window's token table (once).
    pub fn register(&self, table: &Rc<RefCell<TokenTable<TokenTarget>>>) {
        let mut tables = self.tables.borrow_mut();
        tables.retain(|w| w.strong_count() > 0);
        if !tables.iter().any(|w| w.as_ptr() == Rc::as_ptr(table)) {
            tables.push(Rc::downgrade(table));
        }
    }

    pub fn begin(self: &Rc<Self>) -> Busy {
        self.busy.set(self.busy.get() + 1);
        Busy(self.clone())
    }

    /// No drive and no network folder goes while something is written.
    pub fn check_idle(&self) -> Result<(), String> {
        match self.busy.get() {
            0 => Ok(()),
            _ => Err(STILL_COPYING.to_owned()),
        }
    }

    /// Whether `p` is on a drive that was removed.
    pub fn is_gone(&self, p: &Path) -> bool {
        self.gone.borrow().iter().any(|g| p.starts_with(g))
    }

    /// Looks at the drives again: updates the roots every window uses and
    /// handles any that went away.
    pub fn refresh(&self) {
        let drives = self.source.drives();
        let mut roots = media_roots(&drives, &self.dirs);
        roots.extend(self.remote.borrow().iter().map(|r| r.path.clone()));
        let old = self.known.replace(roots.clone());
        // A mount point that is back is no longer gone.
        self.gone
            .borrow_mut()
            .retain(|g| !roots.iter().any(|r| r == g));
        for r in old {
            if !roots.contains(&r) {
                self.drive_removed(&r);
            }
        }
        *self.shared.drives.borrow_mut() = roots;
    }

    /// A drive was pulled out or ejected: its tokens go from every window,
    /// a clipboard or drag that points into it is cleared, what was done on it
    /// can't be undone any more, and a copy in progress will fail with
    /// [`DRIVE_REMOVED`] (`is_gone`).
    pub fn drive_removed(&self, mount_point: &Path) {
        {
            let mut gone = self.gone.borrow_mut();
            if !gone.iter().any(|g| g == mount_point) {
                gone.push(mount_point.to_path_buf());
            }
        }
        let on_it = |t: &TokenTarget| match t {
            TokenTarget::Path(p) => p.starts_with(mount_point),
            _ => false,
        };
        for w in self.tables.borrow().iter() {
            if let Some(table) = w.upgrade() {
                table.borrow_mut().retain(|t| !on_it(t));
            }
        }
        for slot in [&self.shared.clipboard, &self.shared.drag] {
            let points_in = slot
                .borrow()
                .as_ref()
                .is_some_and(|c| c.targets.iter().any(on_it));
            if points_in {
                slot.borrow_mut().take();
            }
        }
        self.remote
            .borrow_mut()
            .retain(|r| !r.path.starts_with(mount_point));
        (self.removed)(mount_point);
    }

    pub fn add_remote(&self, r: Remote) {
        {
            let mut remote = self.remote.borrow_mut();
            remote.retain(|x| x.uri != r.uri);
            remote.push(r);
        }
        self.refresh();
    }

    pub fn remove_remote(&self, uri: &str) {
        let path = self
            .remote
            .borrow()
            .iter()
            .find(|r| r.uri == uri)
            .map(|r| r.path.clone());
        self.remote.borrow_mut().retain(|r| r.uri != uri);
        self.refresh();
        if let Some(p) = path {
            self.drive_removed(&p);
        }
    }

    /// The drives and network folders for the sidebar, each with a token.
    pub fn views(&self, ctx: &AppCtx) -> Vec<DriveView> {
        self.refresh();
        let mut out = Vec::new();
        let mut tokens = ctx.tokens.borrow_mut();
        for d in self.source.drives() {
            let under = d
                .mount_point
                .as_deref()
                .and_then(|m| self.dirs.canonical(m));
            // A mounted drive the desktop keeps elsewhere (the system's own
            // disks) is not a place for the person's files.
            if d.mount_point.is_some() && under.is_none() {
                continue;
            }
            if under.is_none() && !d.removable {
                continue;
            }
            let (token, mounted) = match under {
                Some(p) => (tokens.issue(TokenTarget::Path(p)), true),
                None => (
                    tokens.issue(TokenTarget::Place(format!("{DRIVE_PLACE}{}", d.id))),
                    false,
                ),
            };
            out.push(DriveView {
                label: d.label,
                token,
                mounted,
                removable: d.removable,
                network: false,
            });
        }
        for r in self.remote.borrow().iter() {
            out.push(DriveView {
                label: r.label.clone(),
                token: tokens.issue(TokenTarget::Uri(r.uri.clone())),
                mounted: true,
                removable: false,
                network: true,
            });
        }
        out
    }

    /// The drive a token stands for: a mounted one by its mount point, one
    /// that isn't open by its place.
    fn drive_of(&self, ctx: &AppCtx, token: &str) -> Result<Drive, String> {
        let target = ctx
            .tokens
            .borrow()
            .get(token)
            .cloned()
            .ok_or_else(|| super::NOT_THERE.to_owned())?;
        let drives = self.source.drives();
        match target {
            TokenTarget::Place(name) => {
                let id = name
                    .strip_prefix(DRIVE_PLACE)
                    .ok_or_else(|| NOT_A_DRIVE.to_owned())?;
                drives.into_iter().find(|d| d.id == id)
            }
            TokenTarget::Path(p) => drives.into_iter().find(|d| {
                d.mount_point
                    .as_deref()
                    .and_then(|m| self.dirs.canonical(m))
                    .is_some_and(|c| c == p)
            }),
            TokenTarget::Uri(_) => None,
        }
        .ok_or_else(|| super::NOT_THERE.to_owned())
    }

    /// `FilesMount`: opens a drive that is plugged in.
    pub async fn mount(&self, ctx: &AppCtx, token: &str) -> Result<DriveView, String> {
        let drive = self.drive_of(ctx, token)?;
        let mp = self
            .source
            .mount(&drive.id)
            .await
            .map_err(|_| CANT_OPEN_DRIVE.to_owned())?;
        // Only a drive under the media folders is opened for the person.
        let canon = self
            .dirs
            .canonical(&mp)
            .ok_or_else(|| CANT_OPEN_DRIVE.to_owned())?;
        self.refresh();
        let token = ctx.tokens.borrow_mut().issue(TokenTarget::Path(canon));
        Ok(DriveView {
            label: drive.label,
            token,
            mounted: true,
            removable: drive.removable,
            network: false,
        })
    }

    /// `FilesEject`: refused while anything is being copied.
    pub async fn eject(&self, ctx: &AppCtx, token: &str) -> Result<(), String> {
        self.check_idle()?;
        let drive = self.drive_of(ctx, token)?;
        self.source
            .eject(&drive.id)
            .await
            .map_err(|_| CANT_EJECT.to_owned())?;
        // Its mount point is no longer a place to look in, even before the
        // monitor says so.
        self.refresh();
        if let Some(c) = drive
            .mount_point
            .as_deref()
            .and_then(|m| self.dirs.canonical(m))
        {
            self.drive_removed(&c);
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- GIO source

/// The real source: `gio::VolumeMonitor`, which is udisks2 through gvfs.
pub struct GioDrives;

fn id_of(v: &gio::Volume) -> String {
    v.identifier(gio::VOLUME_IDENTIFIER_KIND_UNIX_DEVICE)
        .or_else(|| v.uuid())
        .map(|s| s.to_string())
        .unwrap_or_else(|| v.name().to_string())
}

fn drive_of_volume(v: &gio::Volume) -> Drive {
    let removable = v.can_eject()
        || v.drive()
            .is_some_and(|d| d.is_removable() || d.is_media_removable());
    Drive {
        id: id_of(v),
        label: pikko_apps_core::files::display_name(std::ffi::OsStr::new(v.name().as_str())),
        mount_point: v.get_mount().and_then(|m| m.root().path()),
        removable,
    }
}

fn volume_by_id(id: &str) -> Option<gio::Volume> {
    gio::VolumeMonitor::get()
        .volumes()
        .into_iter()
        .find(|v| id_of(v) == id)
}

#[async_trait(?Send)]
impl DriveSource for GioDrives {
    fn drives(&self) -> Vec<Drive> {
        gio::VolumeMonitor::get()
            .volumes()
            .iter()
            .map(drive_of_volume)
            .collect()
    }

    async fn mount(&self, id: &str) -> Result<PathBuf, String> {
        let v = volume_by_id(id).ok_or_else(|| CANT_OPEN_DRIVE.to_owned())?;
        if v.get_mount().is_none() {
            v.mount_future(gio::MountMountFlags::NONE, gio::MountOperation::NONE)
                .await
                .map_err(|_| CANT_OPEN_DRIVE.to_owned())?;
        }
        v.get_mount()
            .and_then(|m| m.root().path())
            .ok_or_else(|| CANT_OPEN_DRIVE.to_owned())
    }

    async fn eject(&self, id: &str) -> Result<(), String> {
        let v = volume_by_id(id).ok_or_else(|| CANT_EJECT.to_owned())?;
        if v.can_eject() {
            v.eject_with_operation_future(gio::MountUnmountFlags::NONE, gio::MountOperation::NONE)
                .await
                .map_err(|_| CANT_EJECT.to_owned())
        } else if let Some(m) = v.get_mount() {
            m.unmount_with_operation_future(gio::MountUnmountFlags::NONE, gio::MountOperation::NONE)
                .await
                .map_err(|_| CANT_EJECT.to_owned())
        } else {
            Ok(())
        }
    }

    fn watch(&self, changed: Rc<dyn Fn()>) {
        let monitor = gio::VolumeMonitor::get();
        let c = changed.clone();
        monitor.connect_mount_added(move |_, _| c());
        let c = changed.clone();
        monitor.connect_mount_removed(move |_, _| c());
        let c = changed.clone();
        monitor.connect_volume_added(move |_, _| c());
        let c = changed;
        monitor.connect_volume_removed(move |_, _| c());
    }
}
