//! Where the app and its agentd keep things.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The places the app's agentd uses, and where its program is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// agentd's socket. The real one is the same as Homebrew's agentd and
    /// `pikko` use, so `pikko` in the terminal keeps working.
    pub socket: PathBuf,
    /// agentd's settings folder; its last part is always `pikko`.
    pub config: PathBuf,
    /// agentd's data folder (history, spending); its last part is always `pikko`.
    pub data: PathBuf,
    /// Where Downloads, Documents and Desktop are, when not the home folder
    /// (a practice folder). Honoured by debug builds of agentd only.
    pub files_home: Option<PathBuf>,
    /// agentd's output, kept to 1 MB.
    pub log: PathBuf,
    /// The folder agentd is in: `Contents/MacOS` of the app.
    pub bundle_bin: PathBuf,
    /// The Keychain name the cloud key is kept under, when not the usual
    /// one. Honoured by debug builds of agentd only.
    pub keychain_service: Option<String>,
}

impl Paths {
    /// The person's own: the same socket, settings and history as the
    /// Homebrew agentd.
    pub fn real() -> Paths {
        Self::real_from(&|name| std::env::var_os(name), this_program_folder())
    }

    /// `real()`, from the given environment and program folder.
    pub fn real_from(env: &dyn Fn(&str) -> Option<OsString>, bundle_bin: PathBuf) -> Paths {
        let home = home(env);
        let (config, data) = agentd_defaults(env, &home);
        Paths {
            socket: home.join("Library/Caches/pikko/agentd.sock"),
            config,
            data,
            files_home: None,
            log: home.join("Library/Logs/Plutos/agentd.log"),
            bundle_bin,
            keychain_service: None,
        }
    }

    /// A copy to try, all inside `dir`: its own socket, settings, history,
    /// log, practice folder and Keychain name. It never looks at the usual
    /// socket, so it neither finds nor stops the person's agentd.
    pub fn dev(dir: &Path) -> Paths {
        Paths {
            socket: dir.join("agentd.sock"),
            config: dir.join("config/pikko"),
            data: dir.join("data/pikko"),
            files_home: Some(dir.join("practice")),
            log: dir.join("agentd.log"),
            bundle_bin: this_program_folder(),
            keychain_service: Some("pikko-dev".into()),
        }
    }

    /// The agentd the app starts.
    pub fn agentd(&self) -> PathBuf {
        self.bundle_bin.join("agentd")
    }

    /// What to set and what to clear in agentd's environment, so it uses
    /// these places. The folders are set only when they differ from what
    /// agentd would pick by itself: so the real agentd keeps its history
    /// exactly where the Homebrew one does.
    pub fn agentd_env(&self) -> (Vec<(&'static str, OsString)>, Vec<&'static str>) {
        self.agentd_env_from(&|name| std::env::var_os(name))
    }

    fn agentd_env_from(
        &self,
        env: &dyn Fn(&str) -> Option<OsString>,
    ) -> (Vec<(&'static str, OsString)>, Vec<&'static str>) {
        let (config, data) = agentd_defaults(env, &home(env));
        let mut set = Vec::new();
        let mut clear = Vec::new();
        for (var, want, default) in [
            ("XDG_CONFIG_HOME", &self.config, config),
            ("XDG_DATA_HOME", &self.data, data),
        ] {
            if *want != default
                && let Some(parent) = want.parent()
            {
                set.push((var, parent.as_os_str().to_owned()));
            }
        }
        match &self.files_home {
            Some(dir) => set.push(("PIKKO_FILES_HOME", dir.as_os_str().to_owned())),
            None => clear.push("PIKKO_FILES_HOME"),
        }
        match &self.keychain_service {
            Some(name) => set.push(("PIKKO_KEYCHAIN_SERVICE", name.into())),
            None => clear.push("PIKKO_KEYCHAIN_SERVICE"),
        }
        (set, clear)
    }
}

fn home(env: &dyn Fn(&str) -> Option<OsString>) -> PathBuf {
    env("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// agentd's settings and data folders when nothing tells it otherwise.
fn agentd_defaults(env: &dyn Fn(&str) -> Option<OsString>, home: &Path) -> (PathBuf, PathBuf) {
    let base = |var: &str, fallback: &str| {
        env(var)
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(fallback))
            .join("pikko")
    };
    (
        base("XDG_CONFIG_HOME", ".config"),
        base("XDG_DATA_HOME", ".local/share"),
    )
}

/// The folder this program is in (`Contents/MacOS` in the app).
fn this_program_folder() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
        move |name| {
            pairs
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| OsString::from(v))
        }
    }

    #[test]
    fn the_real_places_are_the_ones_agentd_and_homebrew_use() {
        let e = env(&[("HOME", "/Users/sam")]);
        let p = Paths::real_from(&e, PathBuf::from("/Applications/Plutos.app/Contents/MacOS"));
        assert_eq!(
            p.socket,
            Path::new("/Users/sam/Library/Caches/pikko/agentd.sock")
        );
        assert_eq!(p.config, Path::new("/Users/sam/.config/pikko"));
        assert_eq!(p.data, Path::new("/Users/sam/.local/share/pikko"));
        assert_eq!(
            p.log,
            Path::new("/Users/sam/Library/Logs/Plutos/agentd.log")
        );
        assert_eq!(
            p.agentd(),
            Path::new("/Applications/Plutos.app/Contents/MacOS/agentd")
        );
        let (set, clear) = p.agentd_env_from(&e);
        assert!(set.is_empty(), "{set:?}");
        assert_eq!(clear, ["PIKKO_FILES_HOME", "PIKKO_KEYCHAIN_SERVICE"]);
    }

    #[test]
    fn a_copy_to_try_keeps_everything_in_its_folder() {
        let e = env(&[("HOME", "/Users/sam")]);
        let dir = Path::new("/Users/sam/Library/Caches/plutos-dev");
        let dev = Paths::dev(dir);
        let real = Paths::real_from(&e, PathBuf::new());
        for (a, b) in [
            (&dev.socket, &real.socket),
            (&dev.config, &real.config),
            (&dev.data, &real.data),
            (&dev.log, &real.log),
        ] {
            assert!(a.starts_with(dir), "{a:?}");
            assert_ne!(a, b);
        }
        assert_eq!(dev.keychain_service.as_deref(), Some("pikko-dev"));
        let (set, clear) = dev.agentd_env_from(&e);
        let get = |k: &str| set.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone());
        assert_eq!(get("XDG_CONFIG_HOME"), Some(dir.join("config").into()));
        assert_eq!(get("XDG_DATA_HOME"), Some(dir.join("data").into()));
        assert_eq!(get("PIKKO_FILES_HOME"), Some(dir.join("practice").into()));
        assert_eq!(get("PIKKO_KEYCHAIN_SERVICE"), Some("pikko-dev".into()));
        assert!(clear.is_empty());
    }
}
