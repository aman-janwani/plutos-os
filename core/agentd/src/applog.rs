//! `--log FILE`: agentd's own output, kept to a size by agentd itself.
//!
//! stdout and stderr become a pipe that a thread of this process reads and
//! writes to the file. Nothing outside agentd has to be there for its output
//! to go somewhere (the app that started it may already have gone), and every
//! write is checked against the limit, so the file never passes it.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::FromRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

/// The log never grows past this...
pub const LIMIT: u64 = 1024 * 1024;
/// ...because, when a write would pass it, only about this much of the
/// newest whole lines stays.
pub const KEEP: u64 = 512 * 1024;

/// A file that a write never takes past `limit`.
pub struct CappedFile {
    path: PathBuf,
    limit: u64,
    keep: u64,
}

impl CappedFile {
    pub fn new(path: PathBuf, limit: u64, keep: u64) -> CappedFile {
        CappedFile { path, limit, keep }
    }

    fn open(&self) -> std::io::Result<File> {
        if let Some(dir) = self.path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        OpenOptions::new()
            .read(true)
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&self.path)
    }

    /// Adds `bytes` at the end. When that would pass the limit, older lines
    /// go first; a write bigger than the limit keeps only its end.
    pub fn append(&self, bytes: &[u8]) -> std::io::Result<()> {
        let mut file = self.open()?;
        let len = file.metadata()?.len();
        let add = bytes.len() as u64;
        if len + add > self.limit {
            if add >= self.limit {
                file.set_len(0)?;
                let tail = &bytes[bytes.len() - self.limit as usize..];
                return file.write_all(from_a_whole_line(tail));
            }
            let keep = self.keep.min(self.limit - add).min(len);
            file.seek(SeekFrom::Start(len - keep))?;
            let mut old = Vec::with_capacity(keep as usize);
            (&mut file).take(keep).read_to_end(&mut old)?;
            file.set_len(0)?;
            file.write_all(from_a_whole_line(&old))?;
        }
        file.write_all(bytes)
    }
}

/// `bytes` from just after its first line break (all of it when none).
fn from_a_whole_line(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|b| *b == b'\n') {
        Some(i) => &bytes[i + 1..],
        None => bytes,
    }
}

/// agentd's output going to the log; [`Redirected::finish`] lets the last
/// of it reach the file before the process ends.
pub struct Redirected {
    done: mpsc::Receiver<()>,
}

/// Sends stdout and stderr to `path`, kept to [`LIMIT`].
pub fn redirect(path: &Path) -> std::io::Result<Redirected> {
    let file = CappedFile::new(path.to_path_buf(), LIMIT, KEEP);
    // Opens it (an error here is reported where agentd's output still goes)
    // and cuts an old big one down.
    file.append(b"")?;
    let mut fds = [0; 2];
    // SAFETY: `fds` has room for the two descriptors pipe() makes.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let (read, write) = (fds[0], fds[1]);
    // SAFETY: these only change descriptors this process owns. The reading
    // end is never passed to programs agentd starts; 1 and 2 are, as before.
    unsafe {
        libc::fcntl(read, libc::F_SETFD, libc::FD_CLOEXEC);
        let _ = std::io::stdout().flush();
        libc::dup2(write, 1);
        libc::dup2(write, 2);
        libc::close(write);
    }
    // SAFETY: `read` is a descriptor this process owns and nothing else uses.
    let mut pipe = unsafe { File::from_raw_fd(read) };
    let (tx, done) = mpsc::channel();
    std::thread::Builder::new()
        .name("log".into())
        .spawn(move || {
            let mut buf = vec![0u8; 16 * 1024];
            loop {
                match pipe.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let _ = file.append(&buf[..n]);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            let _ = tx.send(());
        })?;
    Ok(Redirected { done })
}

impl Redirected {
    /// Closes this process's ends of the pipe and waits (briefly) until the
    /// thread has written what was left. A program agentd started that still
    /// holds the pipe doesn't hold this back for more than a second.
    pub fn finish(self) {
        let _ = std::io::stdout().flush();
        if let Ok(null) = File::open("/dev/null") {
            use std::os::fd::AsRawFd;
            // SAFETY: replaces 1 and 2 with /dev/null, closing the pipe there.
            unsafe {
                libc::dup2(null.as_raw_fd(), 1);
                libc::dup2(null.as_raw_fd(), 2);
            }
        }
        let _ = self.done.recv_timeout(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<&str> {
        text.split_inclusive('\n').collect()
    }

    #[test]
    fn appends_never_pass_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let file = CappedFile::new(dir.path().join("logs/agentd.log"), 1000, 500);
        for n in 0..400 {
            file.append(format!("line {n}\n").as_bytes()).unwrap();
            let len = std::fs::metadata(dir.path().join("logs/agentd.log"))
                .unwrap()
                .len();
            assert!(len <= 1000, "{len} after line {n}");
        }
        let text = std::fs::read_to_string(dir.path().join("logs/agentd.log")).unwrap();
        assert!(text.ends_with("line 399\n"));
        // Only whole lines, newest last.
        assert!(text.starts_with("line "), "{text:?}");
        let kept = lines(&text);
        assert!(kept.len() > 30, "{}", kept.len());
    }

    #[test]
    fn one_write_bigger_than_the_limit_keeps_its_end() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agentd.log");
        let file = CappedFile::new(path.clone(), 1000, 500);
        file.append(b"old\n").unwrap();
        let big: String = (0..300).map(|n| format!("big {n}\n")).collect();
        file.append(big.as_bytes()).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.len() <= 1000, "{}", text.len());
        assert!(text.ends_with("big 299\n"));
        assert!(text.starts_with("big "), "{:?}", &text[..10]);
    }

    #[test]
    fn an_old_big_log_is_cut_down_when_it_opens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agentd.log");
        std::fs::write(&path, "an old line\n".repeat(1000)).unwrap();
        let file = CappedFile::new(path.clone(), 1000, 500);
        file.append(b"").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.len() <= 1000);
        assert!(text.starts_with("an old line\n"));
    }
}
