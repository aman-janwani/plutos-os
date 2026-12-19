//! What an app can do, in plain words.

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Info,
    Notice,
    Strong,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionLine {
    pub words: String,
    pub level: Level,
}

pub enum Metadata<'a> {
    /// A `[Context]` block (and optionally `[Session Bus Policy]`) from a Flatpak metadata file.
    Flatpak(&'a str),
    Snap {
        classic: bool,
        plugs: &'a [String],
    },
    Apt,
}

const NOT_SANDBOXED: &str = "Not sandboxed: can see and change anything you can";

fn line(words: &str, level: Level) -> PermissionLine {
    PermissionLine {
        words: words.to_string(),
        level,
    }
}

pub fn permissions_in_words(m: &Metadata) -> Vec<PermissionLine> {
    match m {
        Metadata::Apt => vec![line(NOT_SANDBOXED, Level::Strong)],
        Metadata::Snap { classic: true, .. } => vec![line(NOT_SANDBOXED, Level::Strong)],
        Metadata::Snap {
            classic: false,
            plugs,
        } => {
            let has = |p: &str| plugs.iter().any(|x| x == p);
            let mut out = Vec::new();
            if has("home") {
                out.push(line(
                    "Can see and change the files in your Home folder",
                    Level::Notice,
                ));
            }
            if has("removable-media") {
                out.push(line(
                    "Can see and change files on USB drives and other disks",
                    Level::Notice,
                ));
            }
            if has("network") {
                out.push(line("Can use the internet", Level::Info));
            }
            if has("camera") {
                out.push(line("Can use your camera", Level::Notice));
            }
            if has("audio-record") {
                out.push(line("Can use your microphone", Level::Notice));
            }
            out
        }
        Metadata::Flatpak(block) => flatpak(block),
    }
}

/// What a Flatpak's metadata grants, read once for both the lines and the answers.
struct Context {
    fs: Vec<String>,
    shared: Vec<String>,
    devices: Vec<String>,
    sockets: Vec<String>,
    flatpak_talk: bool,
}

fn context(block: &str) -> Context {
    let mut section = String::from("Context"); // lines before any header count as Context
    let mut fs: Vec<String> = Vec::new();
    let mut shared: Vec<String> = Vec::new();
    let mut devices: Vec<String> = Vec::new();
    let mut sockets: Vec<String> = Vec::new();
    let mut flatpak_talk = false;

    for raw in block.lines() {
        let l = raw.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if let Some(h) = l.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            section = h.to_string();
            continue;
        }
        let Some((k, v)) = l.split_once('=') else {
            continue;
        };
        let (k, v) = (k.trim(), v.trim());
        let items = || {
            v.split(';')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
        };
        match (section.as_str(), k) {
            ("Context", "filesystem" | "filesystems") => {
                // "home:rw" -> "home"; "!host" is a denial and counts for nothing
                fs.extend(
                    items()
                        .filter(|s| !s.starts_with('!'))
                        .map(|s| s.split(':').next().unwrap_or("").to_string()),
                );
            }
            ("Context", "shared") => shared.extend(items()),
            ("Context", "devices") => devices.extend(items()),
            ("Context", "sockets") => sockets.extend(items()),
            ("Context" | "Session Bus Policy", "talk-name") => {
                flatpak_talk |= items().any(|s| s == "org.freedesktop.Flatpak");
            }
            ("Session Bus Policy", "org.freedesktop.Flatpak") => {
                flatpak_talk |= matches!(v, "talk" | "own");
            }
            _ => {}
        }
    }
    Context {
        fs,
        shared,
        devices,
        sockets,
        flatpak_talk,
    }
}

impl Context {
    fn all_files(&self) -> bool {
        self.fs.iter().any(|s| s == "home" || s == "host")
    }
    fn downloads(&self) -> bool {
        self.fs.iter().any(|s| s == "xdg-download")
    }
    /// A folder of the person's own that isn't the whole Home or Downloads
    /// (xdg-pictures, ~/Music…). The desktop's own sockets (xdg-run/…) are
    /// not their files.
    fn other_folders(&self) -> bool {
        self.fs.iter().any(|s| {
            !matches!(s.as_str(), "home" | "host" | "xdg-download") && !s.starts_with("xdg-run/")
        })
    }
    fn internet(&self) -> bool {
        self.shared.iter().any(|s| s == "network")
    }
    fn all_devices(&self) -> bool {
        self.devices.iter().any(|s| s == "all")
    }
    fn sound_server(&self) -> bool {
        self.sockets.iter().any(|s| s == "pulseaudio")
    }
    fn old_display(&self) -> bool {
        self.sockets.iter().any(|s| s == "x11") && !self.sockets.iter().any(|s| s == "fallback-x11")
    }
}

fn flatpak(block: &str) -> Vec<PermissionLine> {
    let c = context(block);
    let mut out = Vec::new();
    if c.all_files() {
        out.push(line("Can see and change all your files", Level::Strong));
    }
    if c.downloads() {
        out.push(line(
            "Can see and change your Downloads folder",
            Level::Notice,
        ));
    }
    if c.internet() {
        out.push(line("Can use the internet", Level::Info));
    }
    if c.all_devices() {
        out.push(line(
            "Can use your camera, microphone and other devices",
            Level::Notice,
        ));
    }
    if c.old_display() {
        out.push(line(
            "Uses an older display system that lets it see other windows",
            Level::Strong,
        ));
    }
    if c.flatpak_talk {
        out.push(line("Can run programs outside its sandbox", Level::Strong));
    }
    out
}

/// One question the App store answers for every app (board: PvAppStore,
/// "What it can do"): what the app may do, and the answer for this one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub what: String,
    pub answer: String,
    pub level: Level,
}

fn answer(what: &str, answer: &str, level: Level) -> Answer {
    Answer {
        what: what.to_string(),
        answer: answer.to_string(),
        level,
    }
}

const ANYTHING: &str = "See and change anything you can";
const NOT_SANDBOXED_ANSWER: &str = "Yes, it isn't sandboxed";

/// The same questions for every sandboxed app, each with its answer, as far
/// as the metadata says. Empty when it doesn't say enough to answer "No"
/// honestly (a Snap in the catalogue: its plugs are only known once
/// installed); the lines of `permissions_in_words` are shown then.
pub fn answers_in_words(m: &Metadata) -> Vec<Answer> {
    match m {
        Metadata::Apt | Metadata::Snap { classic: true, .. } => {
            vec![answer(ANYTHING, NOT_SANDBOXED_ANSWER, Level::Strong)]
        }
        Metadata::Snap { plugs, .. } if plugs.is_empty() => Vec::new(),
        Metadata::Snap { plugs, .. } => {
            let has = |p: &str| plugs.iter().any(|x| x == p);
            let yes_no = |b: bool| if b { "Yes" } else { "No" };
            let files = if has("home") {
                ("Your Home folder", Level::Notice)
            } else {
                ("Only the ones you open with it", Level::Info)
            };
            vec![
                answer("See your files", files.0, files.1),
                answer(
                    "See files on USB drives and other disks",
                    yes_no(has("removable-media")),
                    if has("removable-media") {
                        Level::Notice
                    } else {
                        Level::Info
                    },
                ),
                answer("Use the internet", yes_no(has("network")), Level::Info),
                answer(
                    "Use your camera",
                    yes_no(has("camera")),
                    if has("camera") {
                        Level::Notice
                    } else {
                        Level::Info
                    },
                ),
                answer(
                    "Use your microphone",
                    yes_no(has("audio-record")),
                    if has("audio-record") {
                        Level::Notice
                    } else {
                        Level::Info
                    },
                ),
            ]
        }
        Metadata::Flatpak(block) => {
            let c = context(block);
            let yes_no = |b: bool| if b { "Yes" } else { "No" };
            let files = if c.all_files() {
                ("All of them", Level::Strong)
            } else if c.other_folders() {
                ("Some of your folders", Level::Notice)
            } else if c.downloads() {
                ("Your Downloads folder", Level::Notice)
            } else {
                ("Only the ones you open with it", Level::Info)
            };
            let mut out = vec![
                answer("See your files", files.0, files.1),
                answer("Use the internet", yes_no(c.internet()), Level::Info),
                // Without devices=all, a camera is reached through the
                // desktop's portal, which asks every time.
                if c.all_devices() {
                    answer("Use your camera", "Yes", Level::Notice)
                } else {
                    answer("Use your camera", "Asks each time", Level::Info)
                },
                answer(
                    "Use your microphone",
                    yes_no(c.all_devices() || c.sound_server()),
                    if c.all_devices() || c.sound_server() {
                        Level::Notice
                    } else {
                        Level::Info
                    },
                ),
                answer(
                    "See your other windows",
                    yes_no(c.old_display()),
                    if c.old_display() {
                        Level::Strong
                    } else {
                        Level::Info
                    },
                ),
                answer(
                    "Run programs outside its sandbox",
                    yes_no(c.flatpak_talk),
                    if c.flatpak_talk {
                        Level::Strong
                    } else {
                        Level::Info
                    },
                ),
            ];
            // The strongest first; the order is otherwise kept.
            out.sort_by_key(|a| std::cmp::Reverse(a.level));
            out
        }
    }
}
