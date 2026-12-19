//! Opening drives that could hold a bundle, read-only, through udisks2. Only
//! drives that are not open yet and use a Windows or USB-stick file system
//! (NTFS, exFAT, FAT) are opened, and always with `ro`, so nothing on them can
//! change. EFI system and Windows recovery partitions are never opened.
//!
//! Without `ask`, udisks2 is told not to ask for a password
//! (`auth.no_user_interaction`): USB sticks open, and a drive inside the
//! computer (often the Windows drive) is counted as locked instead. With
//! `ask`, the system may show its password prompt for such a drive.

use std::collections::HashMap;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const UDISKS: &str = "org.freedesktop.UDisks2";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const PARTITION: &str = "org.freedesktop.UDisks2.Partition";

/// Partition types that are never opened: the EFI system partition and the
/// Windows recovery partition (GPT type GUIDs; MBR `0xef` and `0x27`).
const NEVER: &[&str] = &[
    "c12a7328-f81f-11d2-ba4b-00a0c93ec93b",
    "de94bba4-06d1-4d40-a16a-bfd50179d6ac",
    "0xef",
    "0x27",
];

/// File systems a bundle can be on (what Windows writes).
const KINDS: &[&str] = &["ntfs", "exfat", "vfat"];

/// What udisks2 says about one block device.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Candidate {
    pub id_usage: String,
    pub id_type: String,
    pub hint_ignore: bool,
    /// The partition's type, lower case, if it is a partition.
    pub part_type: Option<String>,
    pub mounted: bool,
    pub has_filesystem: bool,
}

/// Whether to open this device to look for a bundle.
pub fn worth_opening(c: &Candidate) -> bool {
    c.has_filesystem
        && !c.mounted
        && !c.hint_ignore
        && c.id_usage == "filesystem"
        && KINDS.contains(&c.id_type.as_str())
        && !c
            .part_type
            .as_deref()
            .is_some_and(|t| NEVER.contains(&t.to_ascii_lowercase().as_str()))
}

/// How the opening went.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Opened {
    /// Opened now (read-only).
    pub opened: u32,
    /// Needs a password that was not asked for, or was not given.
    pub locked: u32,
    /// Could not be opened for another reason (for example a Windows drive
    /// that was not shut down fully).
    pub failed: u32,
}

type Props = HashMap<String, HashMap<String, OwnedValue>>;

fn get<T: TryFrom<OwnedValue>>(p: &Props, iface: &str, name: &str) -> Option<T> {
    p.get(iface)?.get(name)?.try_clone().ok()?.try_into().ok()
}

fn candidate(p: &Props) -> Candidate {
    let mount_points: Vec<Vec<u8>> = get(p, FILESYSTEM, "MountPoints").unwrap_or_default();
    Candidate {
        id_usage: get(p, BLOCK, "IdUsage").unwrap_or_default(),
        id_type: get(p, BLOCK, "IdType").unwrap_or_default(),
        hint_ignore: get(p, BLOCK, "HintIgnore").unwrap_or(false),
        part_type: get::<String>(p, PARTITION, "Type").filter(|t| !t.is_empty()),
        mounted: mount_points.iter().any(|m| !m.is_empty()),
        has_filesystem: p.contains_key(FILESYSTEM),
    }
}

/// Opens, read-only, every drive worth looking on. Failures are counted,
/// never raised: looking goes on with what is open.
pub fn open_drives(ask: bool) -> Opened {
    let mut out = Opened::default();
    let Ok(conn) = zbus::blocking::Connection::system() else {
        return out;
    };
    let objects: HashMap<OwnedObjectPath, Props> = match conn.call_method(
        Some(UDISKS),
        "/org/freedesktop/UDisks2",
        Some("org.freedesktop.DBus.ObjectManager"),
        "GetManagedObjects",
        &(),
    ) {
        Ok(reply) => match reply.body().deserialize() {
            Ok(o) => o,
            Err(_) => return out,
        },
        Err(_) => return out,
    };
    let mut paths: Vec<_> = objects
        .iter()
        .filter(|(_, p)| worth_opening(&candidate(p)))
        .map(|(path, _)| path.clone())
        .collect();
    paths.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    for path in paths {
        let mut opts: HashMap<&str, Value<'_>> = HashMap::new();
        opts.insert("options", Value::from("ro"));
        opts.insert("auth.no_user_interaction", Value::from(!ask));
        let r = conn.call_method(
            Some(UDISKS),
            path.as_str(),
            Some(FILESYSTEM),
            "Mount",
            &(opts,),
        );
        match r {
            Ok(_) => out.opened += 1,
            Err(zbus::Error::MethodError(name, _, _))
                if name.as_str().contains("NotAuthorized") =>
            {
                out.locked += 1
            }
            Err(_) => out.failed += 1,
        }
    }
    out
}
