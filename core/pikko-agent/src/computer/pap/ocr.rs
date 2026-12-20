//! Apps that lie (Task 36): the words on screen, read from the picture of
//! what a risky step would press, against the name the app gave it.
//!
//! - The check reads the approval card's own picture (cut from today's
//!   capture, with the same black-outs) on this computer. Nothing it reads
//!   goes to a model or a phone; only its plain-words warning does.
//! - It runs only if `/usr/bin/tesseract` is there. Nothing installs it,
//!   and without it there is no check and no warning.
//! - A read that fails or takes longer than [`READ_TIMEOUT`] is no read:
//!   no warning either way, and the card says the words weren't checked.
//! - Words are compared whole: "Don't save" is not "Save".
//! - What it can't catch: an app that draws an honest label and does
//!   something else when it is pressed. The picture shows the button, not
//!   what its handler does (the spec's "Apps that lie").

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Where the check looks for its reader. Nothing else is ever run.
pub const TESSERACT: &str = "/usr/bin/tesseract";

/// The reader's fixed arguments: the picture on stdin, the text on stdout,
/// read as one block of text.
pub const TESSERACT_ARGS: [&str; 4] = ["stdin", "stdout", "--psm", "6"];

/// The longest a read may take before it is given up (and the reader
/// stopped).
pub const READ_TIMEOUT: Duration = Duration::from_secs(2);

/// The most text a read keeps.
const MAX_READ_BYTES: u64 = 16 * 1024;

/// What the card adds when the words on screen aren't the node's name.
pub const MISMATCH: &str =
    "The button on screen doesn't say what the app told me. Check before you approve.";

/// What the card says when the words on screen are the node's name.
pub const WORDS_MATCH: &str = "The words on the button match what the app told me.";

/// What the card says when nothing read the words (no reader, a read that
/// failed, a window, or a node with no name to compare).
pub const WORDS_NOT_CHECKED: &str = "I didn't check the words on the button.";

/// What the label check found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelWords {
    NotChecked,
    Match,
    Mismatch,
}

impl LabelWords {
    /// The card's line for it.
    pub fn line(self) -> &'static str {
        match self {
            LabelWords::NotChecked => WORDS_NOT_CHECKED,
            LabelWords::Match => WORDS_MATCH,
            LabelWords::Mismatch => MISMATCH,
        }
    }
}

/// Reads the words in a PNG. `None`: it couldn't (then nothing is said).
pub trait LabelCheck: Send + Sync {
    fn read(&self, png: &[u8]) -> Option<String>;
}

/// [`LabelCheck`] with tesseract, run with [`TESSERACT_ARGS`], an empty
/// environment and [`READ_TIMEOUT`].
#[derive(Debug, Clone)]
pub struct TesseractCheck {
    bin: PathBuf,
    timeout: Duration,
}

impl TesseractCheck {
    /// The check, if [`TESSERACT`] is there; `None` otherwise.
    pub fn installed() -> Option<TesseractCheck> {
        TesseractCheck::at(Path::new(TESSERACT))
    }

    /// The check with the reader at `bin` (tests), if it is a file.
    pub fn at(bin: &Path) -> Option<TesseractCheck> {
        bin.is_file().then(|| TesseractCheck {
            bin: bin.to_path_buf(),
            timeout: READ_TIMEOUT,
        })
    }

    /// The same check with another time limit (tests).
    pub fn with_timeout(mut self, timeout: Duration) -> TesseractCheck {
        self.timeout = timeout;
        self
    }
}

impl LabelCheck for TesseractCheck {
    fn read(&self, png: &[u8]) -> Option<String> {
        let mut command = Command::new(&self.bin);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt as _;
            // No core file: a crash must not leave the picture on disk. (A
            // process's dumpable flag is reset by exec; the limit is not.)
            // SAFETY: only setrlimit, which is async-signal-safe, runs
            // between fork and exec.
            unsafe {
                command.pre_exec(|| {
                    let none = libc::rlimit {
                        rlim_cur: 0,
                        rlim_max: 0,
                    };
                    if libc::setrlimit(libc::RLIMIT_CORE, &none) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        let mut child = command
            .args(TESSERACT_ARGS)
            .env_clear()
            .env("OMP_THREAD_LIMIT", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        // Fed and read on their own threads, so a full pipe never holds
        // up the time limit.
        let mut stdin = child.stdin.take()?;
        let picture = png.to_vec();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&picture);
        });
        let stdout = child.stdout.take()?;
        let reader = std::thread::spawn(move || {
            let mut out = Vec::new();
            let _ = stdout.take(MAX_READ_BYTES).read_to_end(&mut out);
            out
        });
        let end = Instant::now() + self.timeout;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let out = reader.join().ok()?;
                    return status
                        .success()
                        .then(|| String::from_utf8_lossy(&out).into_owned());
                }
                Ok(None) if Instant::now() < end => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }
    }
}

/// The words of `text`: lower case, split at anything that isn't a letter
/// or a digit.
fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Whether `read` (the words on screen) is `name`, word for word, case
/// folded and anything but letters and digits ignored. `None`: the name
/// has no words, so there is nothing to compare.
pub fn label_says(read: &str, name: &str) -> Option<bool> {
    let name = words(name);
    if name.is_empty() {
        return None;
    }
    Some(words(read) == name)
}

/// What `check` makes of the picture against `name`.
pub fn label_words(check: &dyn LabelCheck, png: &[u8], name: &str) -> LabelWords {
    if words(name).is_empty() {
        return LabelWords::NotChecked;
    }
    let Some(read) = check.read(png) else {
        return LabelWords::NotChecked;
    };
    match label_says(&read, name) {
        Some(true) => LabelWords::Match,
        Some(false) => LabelWords::Mismatch,
        None => LabelWords::NotChecked,
    }
}
