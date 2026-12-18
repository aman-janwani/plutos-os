//! `ring_peer SIZE`: the consumer side of a ring that another producer made
//! (the C producer of desktop/pap-qt, Task 42), so a test can check it
//! against [`RingConsumer`], the reference.
//!
//! The ring's memfd is fd 3 and its wake eventfd fd 4; SIZE is the size the
//! producer says it is. It prints `open ok` or `open refused WHY`, then
//! answers one command per line on stdin:
//!
//! - `drain`: reads what is in the ring and prints `frames N`, one line
//!   `frame LEN HASH` per frame (HASH: 64-bit FNV-1a of its bytes, in hex),
//!   `resync 0|1` (whether the producer set the resync flag), then `end`;
//! - `quit`: exits.
//!
//! Linux only, like the ring.

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("ring_peer runs on Linux only");
    std::process::exit(2);
}

#[cfg(target_os = "linux")]
fn main() {
    use std::io::{BufRead, Write};
    use std::os::fd::{FromRawFd, OwnedFd};

    use pap_schema::ring::RingConsumer;

    fn fnv(bytes: &[u8]) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in bytes {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h
    }

    let Some(size) = std::env::args()
        .nth(1)
        .and_then(|s| s.parse::<usize>().ok())
    else {
        eprintln!("usage: ring_peer SIZE (memfd on fd 3, eventfd on fd 4)");
        std::process::exit(2);
    };
    // SAFETY: the test hands this program fds 3 and 4 and nothing else uses
    // them; each is owned exactly once here.
    let (memfd, wake) = unsafe { (OwnedFd::from_raw_fd(3), OwnedFd::from_raw_fd(4)) };
    let out = std::io::stdout();
    let mut out = out.lock();
    let mut ring = match RingConsumer::open_sized(memfd, wake, size) {
        Ok(r) => {
            let _ = writeln!(out, "open ok");
            r
        }
        Err(e) => {
            let _ = writeln!(out, "open refused {e}");
            return;
        }
    };
    let _ = out.flush();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        match line.trim() {
            "drain" => {
                let frames = ring.read();
                let _ = writeln!(out, "frames {}", frames.len());
                for f in &frames {
                    let _ = writeln!(out, "frame {} {:016x}", f.len(), fnv(f));
                }
                let _ = writeln!(out, "resync {}", u8::from(ring.take_resync()));
                let _ = writeln!(out, "end");
            }
            "quit" => break,
            other => {
                let _ = writeln!(out, "unknown {other}");
            }
        }
        let _ = out.flush();
    }
}
