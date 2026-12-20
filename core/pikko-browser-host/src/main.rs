//! Native-messaging host for the Pikko Firefox add-on. The browser starts it
//! and talks to it over stdin and stdout; it talks to agentd's socket, and in
//! `pap` mode to the input helper's.

use std::fs::File;
use std::mem::ManuallyDrop;
use std::os::fd::FromRawFd;
use std::path::PathBuf;

fn main() {
    let socket = std::env::var_os("PIKKO_SOCKET")
        .map(PathBuf::from)
        .or_else(|| pikko_agent::paths::default_socket().ok());
    let agent = pikko_browser_host::SocketAgent::new(socket);
    // The pipe, unbuffered: `pap` mode reads it directly after the first
    // message.
    // SAFETY: fds 0 and 1 are the process's for its whole life, and are
    // never closed through these handles (ManuallyDrop).
    let mut input = ManuallyDrop::new(unsafe { File::from_raw_fd(0) });
    let mut output = ManuallyDrop::new(unsafe { File::from_raw_fd(1) });
    // Ends quietly when the browser closes the pipe.
    let _ = pikko_browser_host::start(&mut input, &mut output, &agent);
}
