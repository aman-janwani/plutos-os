//! The folders the Mac app may look in and tidy, and where they are.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::ipc::Folder;

/// What `app.json` holds.
#[derive(Serialize, Deserialize)]
struct Saved {
    folders: Vec<Folder>,
}

/// The person's choice, kept in a file.
pub(super) struct Folders {
    home: PathBuf,
    file: PathBuf,
    /// `None` until the person has chosen.
    chosen: Mutex<Option<Vec<Folder>>>,
}

impl Folders {
    pub(super) fn load(home: PathBuf, file: PathBuf) -> Folders {
        let chosen = Mutex::new(read(&file));
        Folders { home, file, chosen }
    }

    /// `None` means never chosen, which is not the same as none allowed.
    pub(super) fn chosen(&self) -> Option<Vec<Folder>> {
        self.chosen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The allowed folders and where they are. None before a choice.
    pub(super) fn allowed(&self) -> Vec<(Folder, PathBuf)> {
        self.chosen()
            .unwrap_or_default()
            .into_iter()
            .map(|f| (f, self.home.join(f.name())))
            .collect()
    }

    /// Allows exactly these. When they can't be saved, the old choice stays.
    pub(super) fn choose(&self, folders: &[Folder]) -> std::io::Result<()> {
        // One writer at a time, so memory and file always say the same.
        let mut chosen = self.chosen.lock().unwrap_or_else(|e| e.into_inner());
        let saved = Saved {
            folders: in_order(folders),
        };
        let text = serde_json::to_vec(&saved).map_err(std::io::Error::other)?;
        crate::text::write_atomic(&self.file, &text)?;
        *chosen = Some(saved.folders);
        Ok(())
    }
}

/// Each folder once, in the usual order.
fn in_order(folders: &[Folder]) -> Vec<Folder> {
    Folder::ALL
        .into_iter()
        .filter(|f| folders.contains(f))
        .collect()
}

/// The saved choice. Fails closed: only a missing file means "never chosen";
/// one that can't be read or understood allows no folder at all.
fn read(file: &Path) -> Option<Vec<Folder>> {
    let saved = match std::fs::read(file) {
        Ok(bytes) => serde_json::from_slice::<Saved>(&bytes).ok(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => None,
    };
    if saved.is_none() {
        eprintln!(
            "I couldn't read which folders the app may use, so it may use none until they are chosen again."
        );
    }
    Some(saved.map(|s| in_order(&s.folders)).unwrap_or_default())
}
