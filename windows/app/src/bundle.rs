//! Finding what could come along, and writing the bundle. Reading only: the
//! Windows files are copied, never moved, changed or deleted. Every copy is
//! read back and checked against the original's SHA-256, and the sums go in
//! `checksums.sha256` so the import on Plutos checks each file again. Browser
//! password stores and the Windows credential vault are never copied
//! (`is_forbidden`), and a Wi-Fi password goes only with its own tick.

use crate::bridge::{BundleTarget, Pick};
use crate::host::{Discovery, Drive, FolderFound, Mode, Progress};
use crate::ps;
use pikko_migrate::checksums::{self, CHECKSUMS_FILE, Checksums, LEFT_OUT_FILE};
use pikko_migrate::manifest::{self, Browser, FolderKind, Item, Manifest, MANIFEST_VERSION};
use pikko_migrate::programs::Program;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
use std::os::windows::fs::MetadataExt;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

pub const BUNDLE_DIR: &str = "PlutosBundle";

/// The largest file FAT32 can hold (4 GiB less one byte).
const FAT32_MAX: u64 = (1 << 32) - 1;
const SPARE_MB: u64 = 512;

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute())
}

/// OneDrive placeholders that are not on this PC yet: reading them would
/// start a download, so they are skipped (and counted).
fn cloud_only(_meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        const OFFLINE: u32 = 0x1000;
        const RECALL_ON_OPEN: u32 = 0x4_0000;
        const RECALL_ON_DATA: u32 = 0x40_0000;
        return _meta.file_attributes() & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA) != 0;
    }
    #[cfg(not(windows))]
    false
}

fn is_link(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        return meta.file_attributes() & 0x400 != 0; // reparse point
    }
    #[cfg(not(windows))]
    false
}

/// Something that was not copied, and why, in plain words.
type LeftOut = (String, &'static str);

/// Every plain file under `root`: `(path, rel with '/', bytes)`. Links,
/// cloud-only placeholders and forbidden names are left out, with the reason.
fn walk(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, String, u64)>, left: &mut Vec<LeftOut>) {
    let shown = |p: &Path| p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/");
    let Ok(rd) = fs::read_dir(dir) else {
        left.push((shown(dir), "the folder could not be opened"));
        return;
    };
    for e in rd.flatten() {
        let path = e.path();
        let rel = shown(&path);
        let Ok(meta) = fs::symlink_metadata(&path) else {
            left.push((rel, "it could not be read"));
            continue;
        };
        if is_link(&meta) {
            left.push((rel, "it is a shortcut to somewhere else"));
        } else if manifest::is_forbidden(&rel) {
            left.push((rel, "it holds saved passwords, which are never copied"));
        } else if meta.is_dir() {
            walk(root, &path, out, left);
        } else if meta.is_file() {
            if cloud_only(&meta) {
                left.push((rel, "it is online-only in OneDrive and not on this PC"));
            } else if !checksums::safe_rel(&rel) {
                left.push((rel, "its name can't be used on Plutos"));
            } else {
                out.push((path, rel, meta.len()));
            }
        }
    }
}

fn measure(dir: &Path) -> (u64, u64) {
    let (mut v, mut left) = (Vec::new(), Vec::new());
    walk(dir, dir, &mut v, &mut left);
    (v.iter().map(|f| f.2).sum(), v.len() as u64)
}

/// How many of these files are too big for a FAT32 drive.
fn too_big_for_fat32(sizes: impl Iterator<Item = u64>) -> usize {
    sizes.filter(|&n| n > FAT32_MAX).count()
}

const KNOWN_FOLDERS: &str = r#"
$s = New-Object -ComObject Shell.Application
$o = [ordered]@{
  Documents = [Environment]::GetFolderPath('MyDocuments')
  Desktop = [Environment]::GetFolderPath('Desktop')
  Pictures = [Environment]::GetFolderPath('MyPictures')
  Music = [Environment]::GetFolderPath('MyMusic')
  Videos = [Environment]::GetFolderPath('MyVideos')
  Downloads = $s.NameSpace('shell:Downloads').Self.Path
}
ConvertTo-Json -InputObject $o -Compress
"#;

const PRINTERS: &str = r#"
$n = @(Get-Printer | Where-Object { $_.Name -notmatch 'PDF|XPS|OneNote|Fax' } | ForEach-Object { $_.Name })
ConvertTo-Json -InputObject $n -Compress
"#;

const PROGRAMS: &str = r#"
$k = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*', 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*', 'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*'
$p = @(Get-ItemProperty $k -ErrorAction SilentlyContinue | Where-Object { $_.DisplayName -and -not $_.SystemComponent -and -not $_.ParentKeyName } | ForEach-Object { [ordered]@{ name = [string]$_.DisplayName; publisher = [string]$_.Publisher } })
ConvertTo-Json -InputObject $p -Compress
"#;

const VOLUMES: &str = r#"
$sys = (Get-Partition -DriveLetter C).DiskNumber
$parts = @{}
Get-Partition | Where-Object { $_.DriveLetter } | ForEach-Object { $parts[[string]$_.DriveLetter] = $_.DiskNumber }
$v = @(Get-Volume | Where-Object { $_.DriveLetter -and ($_.DriveType -eq 'Fixed' -or $_.DriveType -eq 'Removable') -and ($_.FileSystem -in 'NTFS', 'exFAT', 'FAT32') } | ForEach-Object {
  [ordered]@{ letter = [string]$_.DriveLetter; label = [string]$_.FileSystemLabel; fs = [string]$_.FileSystem; free_mb = [int64]($_.SizeRemaining / 1MB); on_system_disk = ($parts[[string]$_.DriveLetter] -eq $sys) }
})
ConvertTo-Json -InputObject $v -Compress
"#;

fn browsers(local: &Path, appdata: &Path) -> Vec<(Browser, PathBuf)> {
    let mut out = Vec::new();
    let edge = local.join("Microsoft/Edge/User Data/Default/Bookmarks");
    if edge.is_file() {
        out.push((Browser::Edge, edge));
    }
    let chrome = local.join("Google/Chrome/User Data/Default/Bookmarks");
    if chrome.is_file() {
        out.push((Browser::Chrome, chrome));
    }
    // Firefox keeps bookmarks inside `places.sqlite` next to the browsing
    // history, so only its own bookmark backups are used (newest one).
    if let Ok(profiles) = fs::read_dir(appdata.join("Mozilla/Firefox/Profiles")) {
        let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
        for p in profiles.flatten() {
            let Ok(files) = fs::read_dir(p.path().join("bookmarkbackups")) else { continue };
            for f in files.flatten() {
                let name = f.file_name().to_string_lossy().to_string();
                if !name.ends_with(".jsonlz4") {
                    continue;
                }
                if let Ok(t) = f.metadata().and_then(|m| m.modified())
                    && best.as_ref().is_none_or(|(b, _)| t > *b)
                {
                    best = Some((t, f.path()));
                }
            }
        }
        if let Some((_, path)) = best {
            out.push((Browser::Firefox, path));
        }
    }
    out
}

fn browser_dir(b: Browser) -> &'static str {
    match b {
        Browser::Edge => "edge",
        Browser::Chrome => "chrome",
        Browser::Firefox => "firefox",
    }
}

/// Wi-Fi names, read by exporting without passwords into a folder of ours
/// that is deleted straight after.
fn wifi_names() -> Vec<String> {
    let tmp = std::env::temp_dir().join("pikko-wifi-names");
    let _ = fs::remove_dir_all(&tmp);
    if fs::create_dir_all(&tmp).is_err() {
        return vec![];
    }
    let ok = netsh(&["wlan", "export", "profile", "key=none", &format!("folder={}", tmp.display())]);
    let mut names = Vec::new();
    if ok && let Ok(rd) = fs::read_dir(&tmp) {
        for f in rd.flatten() {
            if let Ok(text) = fs::read_to_string(f.path())
                && let Some(n) = xml_name(&text)
            {
                names.push(n);
            }
        }
    }
    let _ = fs::remove_dir_all(&tmp);
    names.sort();
    names.dedup();
    names
}

/// The profile name: the first `<name>` element.
fn xml_name(xml: &str) -> Option<String> {
    let a = xml.find("<name>")? + 6;
    let b = xml[a..].find("</name>")? + a;
    let raw = &xml[a..b];
    Some(raw.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'"))
}

/// `netsh` started directly with a fixed argument list (no shell).
fn netsh(args: &[&str]) -> bool {
    let mut c = Command::new("netsh");
    c.args(args);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    c.output().map(|o| o.status.success()).unwrap_or(false)
}

pub fn discover() -> Discovery {
    let profile = env_path("USERPROFILE");
    let local = env_path("LOCALAPPDATA");
    let appdata = env_path("APPDATA");
    let mut d = Discovery { user: std::env::var("USERNAME").unwrap_or_default(), ..Default::default() };

    if let (Some(profile), Ok(v)) = (&profile, ps::json(KNOWN_FOLDERS)) {
        for (kind, key) in [
            (FolderKind::Documents, "Documents"),
            (FolderKind::Desktop, "Desktop"),
            (FolderKind::Pictures, "Pictures"),
            (FolderKind::Music, "Music"),
            (FolderKind::Videos, "Videos"),
            (FolderKind::Downloads, "Downloads"),
        ] {
            // Only folders inside the person's own profile are offered.
            let Some(p) = v.get(key).and_then(|x| x.as_str()).map(PathBuf::from) else { continue };
            if p.is_dir() && p.starts_with(profile) {
                let (bytes, files) = measure(&p);
                d.folders.push(FolderFound { kind, path: p, bytes, files });
            }
        }
    }
    if let (Some(local), Some(appdata)) = (&local, &appdata) {
        d.bookmark_files = browsers(local, appdata);
        d.browsers = d.bookmark_files.iter().map(|(b, _)| *b).collect();
        let wp = appdata.join("Microsoft/Windows/Themes/TranscodedWallpaper");
        d.wallpaper = wp.is_file().then_some(wp);
        let fonts = local.join("Microsoft/Windows/Fonts");
        d.fonts = fonts.is_dir().then_some(fonts);
    }
    d.wifi = wifi_names();
    d.printers = ps::json(PRINTERS)
        .map(|v| ps::list(v).into_iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    d.programs = ps::json(PROGRAMS)
        .map(|v| {
            ps::list(v)
                .into_iter()
                .filter_map(|x| {
                    let name = x.get("name")?.as_str()?.trim().to_string();
                    let publisher = x.get("publisher").and_then(|p| p.as_str()).map(str::trim).filter(|p| !p.is_empty()).map(String::from);
                    (!name.is_empty()).then_some(Program { name, publisher })
                })
                .collect()
        })
        .unwrap_or_default();
    d
}

/// Where a bundle may go. Replace wipes the whole system disk, so nothing on
/// it is offered. Beside also allows a folder on C: itself.
pub fn targets(mode: Mode) -> Vec<(Drive, BundleTarget)> {
    let Ok(v) = ps::json(VOLUMES) else { return vec![] };
    let mut out = Vec::new();
    for x in ps::list(v) {
        let Some(letter) = x.get("letter").and_then(|l| l.as_str()).filter(|l| l.len() == 1 && l.chars().all(|c| c.is_ascii_alphabetic())) else {
            continue;
        };
        let letter = letter.to_ascii_uppercase();
        let on_system = x.get("on_system_disk").and_then(|b| b.as_bool()).unwrap_or(true);
        let free_mb = x.get("free_mb").and_then(|n| n.as_u64()).unwrap_or(0);
        let label = x.get("label").and_then(|l| l.as_str()).unwrap_or("").to_string();
        let fat32 = x.get("fs").and_then(|f| f.as_str()).is_some_and(|f| f.eq_ignore_ascii_case("FAT32"));
        // Replace wipes the whole system disk: nothing on it is offered.
        if on_system && mode == Mode::Replace {
            continue;
        }
        let shown = if letter == "C" {
            format!("This PC (C:), in a folder named {BUNDLE_DIR}")
        } else if label.is_empty() {
            format!("Drive {letter}:")
        } else {
            format!("{label} ({letter}:)")
        };
        out.push((
            Drive { label: shown, free_mb },
            BundleTarget { drive: letter.clone(), root: PathBuf::from(format!("{letter}:\\{BUNDLE_DIR}")), fat32 },
        ));
    }
    out
}

struct Meter<'a> {
    total: u64,
    done: u64,
    progress: &'a dyn Fn(Progress),
}

impl Meter<'_> {
    fn add(&mut self, n: u64) {
        self.done += n;
        (self.progress)(Progress { phase: "bundle", done: self.done, total: self.total });
    }
}

/// Writes the bundle: files first (each one read back and checked), then the
/// checksum list and the list of what was left out, and `manifest.json` last,
/// so a bundle that has a manifest is a finished one. Then checks it.
pub fn write(
    target: &BundleTarget,
    picks: &[Pick],
    d: &Discovery,
    free_mb: u64,
    progress: &dyn Fn(Progress),
) -> Result<String, String> {
    let root = &target.root;
    if root.join("manifest.json").exists() {
        return Err(format!("A bundle is already in the {BUNDLE_DIR} folder on that drive. Rename or move it first, so nothing is overwritten."));
    }
    if fs::read_dir(root).is_ok_and(|mut r| r.next().is_some()) {
        return Err(format!(
            "The {BUNDLE_DIR} folder on that drive already has things in it, perhaps from a try that did not finish. Rename it or delete it first, so nothing in it is overwritten."
        ));
    }

    // What will be copied, worked out before anything is written.
    let mut files: Vec<(PathBuf, String, u64)> = Vec::new(); // (from, rel to root with '/', bytes)
    let mut items: Vec<Item> = Vec::new();
    let mut left: Vec<LeftOut> = Vec::new();
    for pick in picks {
        match pick {
            Pick::Folder(kind) => {
                let Some(f) = d.folders.iter().find(|f| f.kind == *kind) else { continue };
                let dir = format!("files/{kind:?}");
                let (mut list, mut here) = (Vec::new(), Vec::new());
                walk(&f.path, &f.path, &mut list, &mut here);
                left.extend(here.into_iter().map(|(r, why)| (format!("{kind:?}/{r}"), why)));
                let (mut bytes, mut count) = (0, 0);
                for (from, rel, len) in list {
                    bytes += len;
                    count += 1;
                    files.push((from, format!("{dir}/{rel}"), len));
                }
                items.push(Item::Folder { kind: *kind, rel: dir, bytes, files: count });
            }
            Pick::Bookmarks(b) => {
                let Some((_, from)) = d.bookmark_files.iter().find(|(x, _)| x == b) else { continue };
                let name = from.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let rel = format!("bookmarks/{}/{name}", browser_dir(*b));
                let len = fs::metadata(from).map(|m| m.len()).unwrap_or(0);
                files.push((from.clone(), rel.clone(), len));
                items.push(Item::Bookmarks { browser: *b, rel });
            }
            Pick::Wallpaper => {
                if let Some(from) = &d.wallpaper {
                    let rel = "wallpaper/wallpaper.jpg".to_string();
                    let len = fs::metadata(from).map(|m| m.len()).unwrap_or(0);
                    files.push((from.clone(), rel.clone(), len));
                    items.push(Item::Wallpaper { rel });
                }
            }
            Pick::Fonts => {
                if let Some(dir) = &d.fonts {
                    let (mut list, mut here) = (Vec::new(), Vec::new());
                    walk(dir, dir, &mut list, &mut here);
                    left.extend(here.into_iter().map(|(r, why)| (format!("Fonts/{r}"), why)));
                    for (from, rel, len) in list {
                        files.push((from, format!("fonts/{rel}"), len));
                    }
                    items.push(Item::Fonts { rel: "fonts".into() });
                }
            }
            Pick::Printers => {
                items.extend(d.printers.iter().map(|n| Item::Printer { name: n.clone() }));
            }
            Pick::Wifi(_) | Pick::WifiPasswords | Pick::Programs => {}
        }
    }
    if target.fat32 {
        let big = too_big_for_fat32(files.iter().map(|f| f.2));
        if big > 0 {
            return Err(format!(
                "{big} of the files are bigger than 4 GB, and that drive (FAT32) can't hold files that big. Choose a drive formatted as NTFS or exFAT, or untick the folder that has them."
            ));
        }
    }
    let total: u64 = files.iter().map(|f| f.2).sum();
    let have = free_mb.saturating_sub(SPARE_MB) * 1024 * 1024;
    if total > have {
        return Err(format!(
            "There is not enough room on that drive: the bundle needs about {} GB and it has about {} GB free. Choose another drive or bring less.",
            total.div_ceil(1 << 30),
            have >> 30
        ));
    }

    fs::create_dir_all(root).map_err(|_| "The bundle folder could not be made on that drive.".to_string())?;
    let mut sums = Checksums::new();
    let mut meter = Meter { total, done: 0, progress };
    for (from, rel, len) in &files {
        match checksums::copy_checked(from, &root.join(rel)) {
            Ok(sum) => {
                sums.insert(rel, sum).map_err(|e| e.to_string())?;
                meter.add(*len);
            }
            Err(e) => {
                let _ = fs::remove_file(root.join(rel));
                left.push((
                    rel.strip_prefix("files/").unwrap_or(rel).to_string(),
                    if e.kind() == std::io::ErrorKind::InvalidData {
                        "the copy did not match the original, so it was not kept"
                    } else {
                        "it could not be copied (it may be open in another program)"
                    },
                ));
            }
        }
    }

    // Wi-Fi: one profile at a time, exported by Windows; a password only with its own tick.
    let with_passwords = picks.contains(&Pick::WifiPasswords);
    for pick in picks {
        let Pick::Wifi(name) = pick else { continue };
        if !d.wifi.contains(name) {
            continue;
        }
        let n = items.iter().filter(|i| matches!(i, Item::WifiProfile { .. })).count();
        let stage = root.join("wifi").join(format!(".stage{n}"));
        let _ = fs::create_dir_all(&stage);
        let ok = netsh(&[
            "wlan",
            "export",
            "profile",
            &format!("name={name}"),
            if with_passwords { "key=clear" } else { "key=none" },
            &format!("folder={}", stage.display()),
        ]);
        let exported = fs::read_dir(&stage).ok().and_then(|mut r| r.find_map(|e| e.ok())).map(|e| e.path());
        let rel = format!("wifi/{n}.xml");
        let placed = match (ok, exported) {
            (true, Some(file)) => fs::rename(&file, root.join(&rel)).is_ok(),
            _ => false,
        };
        let summed = placed && checksums::hash_file(&root.join(&rel)).ok().is_some_and(|s| sums.insert(&rel, s).is_ok());
        if summed {
            items.push(Item::wifi(name, with_passwords, &rel));
        } else {
            let _ = fs::remove_file(root.join(&rel));
            left.push((format!("Wi-Fi {name}"), "Windows could not export it"));
        }
        let _ = fs::remove_dir_all(&stage);
    }
    let _ = fs::remove_dir(root.join("wifi"));

    sums.save(&root.join(CHECKSUMS_FILE)).map_err(|e| e.to_string())?;
    if !left.is_empty() {
        let mut text = String::from("These were not copied into the bundle. The originals are still on Windows.\r\n\r\n");
        for (what, why) in &left {
            text.push_str(&format!("{what}: {why}\r\n"));
        }
        let _ = fs::write(root.join(LEFT_OUT_FILE), text);
    }

    let programs = if picks.contains(&Pick::Programs) { d.programs.clone() } else { vec![] };
    let m = Manifest {
        version: MANIFEST_VERSION,
        created_unix: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|t| t.as_secs()).unwrap_or(0),
        windows_user: d.user.clone(),
        items,
        programs,
        checksums: Some(CHECKSUMS_FILE.into()),
    };
    // Check the finished folder before the manifest marks it complete.
    m.validate().map_err(|e| e.to_string())?;
    manifest::verify_bundle(root, &m).map_err(|e| e.to_string())?;
    m.save(&root.join("manifest.json")).map_err(|e| e.to_string())?;

    let extra = match left.len() {
        0 => String::new(),
        n => format!(" {n} item(s) were left out; the list is in {LEFT_OUT_FILE} in that folder."),
    };
    Ok(format!(
        "Your things are saved in the {BUNDLE_DIR} folder, and every copy was checked against the original. Nothing was moved or deleted on Windows.{extra}"
    ))
}

#[cfg(test)]
mod tests {
    //! These run on the Windows CI runner, on a real NTFS disk.
    use super::*;
    use crate::host::FolderFound;
    use pikko_migrate::checksums::{hash_file, verify_all};
    use std::time::{Duration, SystemTime};

    const TAKEN: u64 = 981_158_400; // 3 Feb 2001, the date the photo fixture keeps

    fn put(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    /// A small Windows profile: photos (one with an old date, one with a
    /// non-English name, one in a sub-folder) and documents.
    fn profile(base: &Path) -> Discovery {
        let pics = base.join("Pictures");
        let docs = base.join("Documents");
        put(&pics.join("beach.jpg"), &(0..200_000u32).map(|i| (i % 251) as u8).collect::<Vec<_>>());
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(TAKEN);
        fs::File::options().write(true).open(pics.join("beach.jpg")).unwrap().set_modified(t).unwrap();
        put(&pics.join("2019/Ünïcode 写真.png"), b"png bytes");
        put(&docs.join("tax 2025.pdf"), b"%PDF-1.7 pretend");
        put(&docs.join("notes/empty.txt"), b"");
        let (pb, pf) = measure(&pics);
        let (db, df) = measure(&docs);
        Discovery {
            user: "Asha".into(),
            folders: vec![
                FolderFound { kind: FolderKind::Pictures, path: pics, bytes: pb, files: pf },
                FolderFound { kind: FolderKind::Documents, path: docs, bytes: db, files: df },
            ],
            ..Default::default()
        }
    }

    fn target(root: PathBuf, fat32: bool) -> BundleTarget {
        BundleTarget { drive: "T".into(), root, fat32 }
    }

    fn snapshot(dir: &Path) -> Vec<(PathBuf, [u8; 32], SystemTime)> {
        let (mut v, mut l) = (Vec::new(), Vec::new());
        walk(dir, dir, &mut v, &mut l);
        let mut out: Vec<_> = v
            .into_iter()
            .map(|(p, _, _)| {
                let sum = hash_file(&p).unwrap();
                let t = fs::metadata(&p).unwrap().modified().unwrap();
                (p, sum, t)
            })
            .collect();
        out.sort();
        out
    }

    const PICKS: &[Pick] = &[Pick::Folder(FolderKind::Pictures), Pick::Folder(FolderKind::Documents)];

    fn write_to(dir: &Path) -> (Discovery, PathBuf, Result<String, String>) {
        let d = profile(&dir.join("profile"));
        let root = dir.join("drive").join(BUNDLE_DIR);
        let r = write(&target(root.clone(), false), PICKS, &d, 10_000, &|_| {});
        (d, root, r)
    }

    #[test]
    fn bundle_has_every_file_checked_and_windows_is_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let d = profile(&dir.path().join("profile"));
        let before = snapshot(&dir.path().join("profile"));
        let root = dir.path().join("drive").join(BUNDLE_DIR);
        let words = write(&target(root.clone(), false), PICKS, &d, 10_000, &|_| {}).unwrap();
        // Same bytes and the same dates on Windows afterwards.
        assert_eq!(snapshot(&dir.path().join("profile")), before, "Windows files changed");
        assert!(words.contains("checked"), "{words}");

        let m = Manifest::load(&root.join("manifest.json")).unwrap();
        assert_eq!(m.checksums.as_deref(), Some(CHECKSUMS_FILE));
        let sums = Checksums::load(&root.join(CHECKSUMS_FILE)).unwrap();
        assert_eq!(sums.len(), 4);
        verify_all(&root, &sums).unwrap();
        assert!(sums.get("files/Pictures/2019/Ünïcode 写真.png").is_some());

        let beach = root.join("files/Pictures/beach.jpg");
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(TAKEN);
        assert_eq!(fs::metadata(&beach).unwrap().modified().unwrap(), t);
        assert!(!root.join(LEFT_OUT_FILE).exists());
        // `sha256sum -c` style: every line names a file that is there.
        for line in fs::read_to_string(root.join(CHECKSUMS_FILE)).unwrap().lines() {
            assert!(root.join(&line[66..]).is_file(), "{line}");
        }
    }

    #[test]
    fn a_finished_bundle_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let (d, root, r) = write_to(dir.path());
        r.unwrap();
        let manifest_before = fs::read(root.join("manifest.json")).unwrap();
        let again = write(&target(root.clone(), false), PICKS, &d, 10_000, &|_| {});
        assert!(again.unwrap_err().contains("already"));
        assert_eq!(fs::read(root.join("manifest.json")).unwrap(), manifest_before);
    }

    #[test]
    fn an_unfinished_folder_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let d = profile(&dir.path().join("profile"));
        let root = dir.path().join("drive").join(BUNDLE_DIR);
        put(&root.join("files/Pictures/half.jpg"), b"half");
        let r = write(&target(root.clone(), false), PICKS, &d, 10_000, &|_| {});
        assert!(r.unwrap_err().contains("already has things in it"));
        assert_eq!(fs::read(root.join("files/Pictures/half.jpg")).unwrap(), b"half");
        assert!(!root.join("manifest.json").exists());
    }

    #[test]
    fn too_little_room_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let d = profile(&dir.path().join("profile"));
        let root = dir.path().join("drive").join(BUNDLE_DIR);
        let r = write(&target(root.clone(), false), PICKS, &d, SPARE_MB, &|_| {});
        assert!(r.unwrap_err().contains("not enough room"));
        assert!(!root.exists());
    }

    #[test]
    fn fat32_refuses_files_of_4_gb_or_more() {
        assert_eq!(too_big_for_fat32([1, FAT32_MAX, FAT32_MAX + 1, 5 << 30].into_iter()), 2);
        assert_eq!(too_big_for_fat32([0u64; 0].into_iter()), 0);
    }

    #[test]
    fn saved_passwords_and_shortcuts_are_left_out_and_listed() {
        let dir = tempfile::tempdir().unwrap();
        let mut d = profile(&dir.path().join("profile"));
        let docs = d.folders[1].path.clone();
        put(&docs.join("Chrome/Login Data"), b"secret");
        d.folders[1].files += 1;
        let root = dir.path().join("drive").join(BUNDLE_DIR);
        let words = write(&target(root.clone(), false), PICKS, &d, 10_000, &|_| {}).unwrap();
        assert!(words.contains(LEFT_OUT_FILE), "{words}");
        assert!(!root.join("files/Documents/Chrome/Login Data").exists());
        let listed = fs::read_to_string(root.join(LEFT_OUT_FILE)).unwrap();
        assert!(listed.contains("Documents/Chrome/Login Data: it holds saved passwords"), "{listed}");
    }

    /// Writes a bundle for the cross-check job: CI sets PLUTOS_E2E_BUNDLE to a
    /// folder, uploads it, and a Linux job runs the real Plutos import on it.
    #[test]
    fn writes_a_bundle_for_the_plutos_import_check() {
        let Some(out) = std::env::var_os("PLUTOS_E2E_BUNDLE").map(PathBuf::from) else { return };
        let dir = tempfile::tempdir().unwrap();
        let d = profile(&dir.path().join("profile"));
        let _ = fs::remove_dir_all(&out);
        write(&target(out.clone(), false), PICKS, &d, 10_000, &|_| {}).unwrap();
        assert!(out.join("manifest.json").is_file());
    }
}
