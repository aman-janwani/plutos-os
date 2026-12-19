//! The page's only way to ask for anything. A call is a fixed, closed enum:
//! no path, command line or program name can be sent, and a field that is not
//! in the list is an error (`deny_unknown_fields`). Anything that points at a
//! disk or a drive is a token the host issued earlier.

use crate::host::{Discovery, Drive, Host, ImageFiles, Mode, Progress};
use pikko_migrate::manifest::{Browser, FolderKind};
use pikko_usbtool::UsbDevice;
use pikko_win_core::actions::{self, ActionId, Backup, Confirmation};
use pikko_win_core::checks::{self, WinCheck};
use pikko_win_core::shrink::{self, ShrinkConfirmation, ShrinkPlan};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// What the page may ask for. The first ten are the calls of the plan; the
/// rest (`AckBackup`, `SkipBackup`, `SetMode`, `SetPicks`, `ListDrives`) carry
/// the person's own choices to the host, since the plan's calls have no field
/// for them and the page must not be able to name anything else.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum WinCall {
    PcReport,
    RunAction { id: ActionId, confirm: String },
    AckBackup,
    SkipBackup { typed: String },
    SetMode { mode: Mode },
    CollectPlan,
    SetPicks { picks: Vec<Pick> },
    ShrinkPlan,
    ShrinkWindows { mb: u64, confirm: String },
    ListDrives,
    WriteBundle { drive_token: String },
    DownloadImage,
    VerifyImage,
    ListSticks,
    WriteStick { token: String, typed_name: String },
}

/// One thing the person ticked. Names are checked against what the host found.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Pick {
    Folder(FolderKind),
    Bookmarks(Browser),
    Wallpaper,
    Fonts,
    /// A saved Wi-Fi network (name only; its password is a separate tick).
    Wifi(String),
    /// The separate "include passwords" tick: Wi-Fi passwords only.
    WifiPasswords,
    Printers,
    Programs,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    pub id: u32,
    pub call: WinCall,
}

/// What the host sends back. Plain data and plain words.
#[derive(Debug, Serialize, PartialEq)]
#[serde(tag = "type")]
pub enum WinReply {
    Report { checks: Vec<WinCheck>, room_mb: u64, blocked: bool },
    ActionDone { code: i32 },
    Ok,
    Plan(DiscoveryView),
    ShrinkInfo(ShrinkInfo),
    Shrunk { free_mb_after: u64, enough: bool, words: String, restart_into_usb: bool },
    Drives { drives: Vec<DriveView> },
    BundleWritten { words: String },
    Downloaded { name: String },
    Verified,
    Sticks { sticks: Vec<StickView> },
    StickWritten { words: String },
    Refused { words: String },
}

#[derive(Debug, Serialize, PartialEq)]
pub struct DiscoveryView {
    pub folders: Vec<FolderView>,
    pub browsers: Vec<Browser>,
    pub wallpaper: bool,
    pub fonts: bool,
    pub wifi: Vec<String>,
    pub printers: Vec<String>,
    pub programs: Vec<ProgramView>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct FolderView {
    pub kind: FolderKind,
    pub bytes: u64,
    pub files: u64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct ProgramView {
    pub name: String,
    pub publisher: Option<String>,
    /// "builtin", "flatpak", "web" or "keep-windows".
    pub kind: &'static str,
    pub target: String,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct ShrinkInfo {
    /// Room Pikko needs (the minimum) and the most Windows says can be freed.
    pub min_free_mb: u64,
    pub max_free_mb: u64,
    pub already_free_mb: u64,
    pub confirm_word: &'static str,
    /// Set when it can't be done: plain steps and Replace instead.
    pub refusal: Option<String>,
    pub offer_replace: bool,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct DriveView {
    pub token: String,
    pub label: String,
    pub free_mb: u64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct StickView {
    pub token: String,
    pub name: String,
    pub size_gb: u64,
    pub usable: bool,
    pub why_not: Option<String>,
}

/// Where a bundle may go: a host-built folder on a drive, never typed by the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleTarget {
    pub drive: String,
    pub root: std::path::PathBuf,
    /// The drive is FAT32, which can't hold a file of 4 GB or more.
    pub fat32: bool,
}

/// Everything the host remembers between calls.
#[derive(Default)]
pub struct Session {
    backup: Option<Backup>,
    mode: Option<Mode>,
    discovery: Option<Discovery>,
    picks: Vec<Pick>,
    drives: HashMap<String, (Drive, BundleTarget)>,
    sticks: HashMap<String, UsbDevice>,
    image: Option<ImageFiles>,
    verified: bool,
    bundle_drive: Option<String>,
    counter: u32,
}

fn refused(words: &str) -> WinReply {
    WinReply::Refused { words: words.into() }
}

impl Session {
    fn token(&mut self, kind: &str) -> String {
        self.counter += 1;
        format!("{kind}-{}", self.counter)
    }

    /// Runs one call. Long ones report through `progress`.
    pub fn handle(&mut self, call: WinCall, host: &dyn Host, progress: &dyn Fn(Progress)) -> WinReply {
        match call {
            WinCall::PcReport => {
                host.refresh();
                let p = host.probe();
                let checks = checks::pc_report(p);
                let blocked = checks.iter().any(|c| c.status == checks::Status::Block);
                WinReply::Report { room_mb: checks::room_mb(p), checks, blocked }
            }
            WinCall::RunAction { id, confirm } => {
                let Some(token) = Confirmation::new(id, &confirm) else {
                    return refused("Please press the button to confirm.");
                };
                match actions::run_action(id, Some(&token), host.runner()) {
                    Ok(0) => {
                        host.refresh();
                        WinReply::ActionDone { code: 0 }
                    }
                    Ok(code) => WinReply::ActionDone { code },
                    Err(_) => refused("That did not work. Nothing else was changed."),
                }
            }
            WinCall::AckBackup => {
                self.backup = Some(Backup::acknowledged());
                WinReply::Ok
            }
            WinCall::SkipBackup { typed } => match Backup::skip(&typed) {
                Ok(b) => {
                    self.backup = Some(b);
                    WinReply::Ok
                }
                Err(words) => refused(words),
            },
            WinCall::SetMode { mode } => {
                self.mode = Some(mode);
                // The bundle drive list depends on the mode.
                self.drives.clear();
                self.bundle_drive = None;
                WinReply::Ok
            }
            WinCall::CollectPlan => {
                let d = host.discover();
                let view = view_of(&d);
                self.discovery = Some(d);
                WinReply::Plan(view)
            }
            WinCall::SetPicks { picks } => {
                let Some(d) = &self.discovery else {
                    return refused("Look at what can be brought first.");
                };
                for p in &picks {
                    if let Pick::Wifi(n) = p && !d.wifi.contains(n) {
                        return refused("That Wi-Fi network was not found.");
                    }
                    if let Pick::Folder(k) = p && !d.folders.iter().any(|f| f.kind == *k) {
                        return refused("That folder was not found.");
                    }
                    if let Pick::Bookmarks(b) = p && !d.browsers.contains(b) {
                        return refused("Those bookmarks were not found.");
                    }
                }
                self.picks = picks;
                WinReply::Ok
            }
            WinCall::ShrinkPlan => {
                if self.mode != Some(Mode::Beside) {
                    return refused("Making room is only for installing beside Windows.");
                }
                host.refresh();
                let p = host.probe();
                let (smallest, current) = p.shrink_range_mb();
                let already = p.unallocated_mb();
                let max = already.saturating_add(current.saturating_sub(smallest.saturating_add(shrink::MARGIN_MB)));
                let refusal = shrink::shrink_plan(p, shrink::MIN_LINUX_MB).err().map(|r| r.words());
                WinReply::ShrinkInfo(ShrinkInfo {
                    min_free_mb: shrink::MIN_LINUX_MB,
                    max_free_mb: max,
                    already_free_mb: already,
                    confirm_word: shrink::SHRINK_CONFIRM_WORD,
                    offer_replace: refusal.is_some(),
                    refusal,
                })
            }
            WinCall::ShrinkWindows { mb, confirm } => {
                if self.mode != Some(Mode::Beside) {
                    return refused("Making room is only for installing beside Windows.");
                }
                host.refresh();
                let p = host.probe();
                let plan: ShrinkPlan = match shrink::shrink_plan(p, mb) {
                    Ok(plan) => plan,
                    Err(r) => return refused(&r.words()),
                };
                let confirmation = ShrinkConfirmation::new(&plan, &confirm);
                match shrink::run_shrink(&plan, p, host.shrinker(), confirmation.as_ref(), self.backup.as_ref()) {
                    Ok(rep) => WinReply::Shrunk {
                        free_mb_after: rep.unallocated_after_mb,
                        enough: rep.enough,
                        // Restart into the USB only after it succeeded.
                        restart_into_usb: rep.enough,
                        words: rep.words,
                    },
                    Err(r) => refused(&r.words()),
                }
            }
            WinCall::ListDrives => {
                let Some(mode) = self.mode else {
                    return refused("Choose how to install first.");
                };
                self.drives.clear();
                let mut out = Vec::new();
                for (drive, target) in host.bundle_targets(mode) {
                    let token = self.token("drive");
                    out.push(DriveView { token: token.clone(), label: drive.label.clone(), free_mb: drive.free_mb });
                    self.drives.insert(token, (drive, target));
                }
                WinReply::Drives { drives: out }
            }
            WinCall::WriteBundle { drive_token } => {
                let Some((drive, target)) = self.drives.get(&drive_token).cloned() else {
                    return refused("Choose a drive from the list.");
                };
                let Some(d) = &self.discovery else {
                    return refused("Look at what can be brought first.");
                };
                match host.write_bundle(&target, &self.picks, d, drive.free_mb, progress) {
                    Ok(words) => {
                        self.bundle_drive = Some(target.drive.clone());
                        WinReply::BundleWritten { words }
                    }
                    Err(words) => refused(&words),
                }
            }
            WinCall::DownloadImage => match host.download(progress) {
                Ok(files) => {
                    let name = files.iso_name.clone();
                    self.image = Some(files);
                    self.verified = false;
                    WinReply::Downloaded { name }
                }
                Err(words) => refused(&words),
            },
            WinCall::VerifyImage => {
                let Some(files) = &self.image else {
                    return refused("Download the image first.");
                };
                match host.verify(files) {
                    Ok(()) => {
                        self.verified = true;
                        WinReply::Verified
                    }
                    Err(words) => {
                        self.verified = false;
                        refused(&words)
                    }
                }
            }
            WinCall::ListSticks => {
                self.sticks.clear();
                let mut out = Vec::new();
                for d in host.sticks() {
                    let token = self.token("stick");
                    let (usable, why_not) = if d.is_system {
                        (false, Some("This computer runs from it.".to_string()))
                    } else if !d.removable {
                        (false, Some("It is not a USB stick.".to_string()))
                    } else {
                        (true, None)
                    };
                    out.push(StickView {
                        token: token.clone(),
                        name: d.name.clone(),
                        size_gb: d.size_bytes / 1_000_000_000,
                        usable,
                        why_not,
                    });
                    self.sticks.insert(token, d);
                }
                WinReply::Sticks { sticks: out }
            }
            WinCall::WriteStick { token, typed_name } => {
                if !self.verified {
                    return refused("The image must be checked first.");
                }
                let (Some(files), Some(dev)) = (&self.image, self.sticks.get(&token)) else {
                    return refused("Choose a stick from the list.");
                };
                // The bundle can't live on the stick: it is written raw.
                if let Some(drive) = &self.bundle_drive
                    && host.stick_holds_drive(dev, drive)
                {
                    return refused("Your bundle is on this stick, and writing would erase it. Choose a different stick or move the bundle first.");
                }
                match host.write_stick(files, dev, &typed_name, progress) {
                    Ok(words) => WinReply::StickWritten { words },
                    Err(words) => refused(&words),
                }
            }
        }
    }
}

fn view_of(d: &Discovery) -> DiscoveryView {
    use pikko_migrate::programs::Mapping;
    DiscoveryView {
        folders: d.folders.iter().map(|f| FolderView { kind: f.kind, bytes: f.bytes, files: f.files }).collect(),
        browsers: d.browsers.clone(),
        wallpaper: d.wallpaper.is_some(),
        fonts: d.fonts.is_some(),
        wifi: d.wifi.clone(),
        printers: d.printers.clone(),
        programs: pikko_migrate::programs::map_programs(&d.programs)
            .into_iter()
            .map(|(p, m)| {
                let (kind, target) = match m {
                    Mapping::BuiltIn(n) => ("builtin", n),
                    Mapping::Flatpak { name, .. } => ("flatpak", name),
                    Mapping::Web { url_name } => ("web", url_name),
                    Mapping::KeepWindows { reason } => ("keep-windows", reason),
                };
                ProgramView { name: p.name, publisher: p.publisher, kind, target }
            })
            .collect(),
    }
}

/// Reads one message from the page. Anything that is not exactly an
/// `Envelope` (unknown field, unknown call, a path) is an error.
pub fn parse(text: &str) -> Result<Envelope, String> {
    serde_json::from_str(text).map_err(|_| "That request is not allowed.".to_string())
}
