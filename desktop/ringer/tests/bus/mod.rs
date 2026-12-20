//! A bus of its own for a test: `dbus-daemon`, as on every Linux desktop.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

/// The bus, gone with the test however it ends: one left behind would keep whoever reads the
/// test's output waiting.
pub struct Bus {
    daemon: Child,
    pub address: String,
}

impl Bus {
    pub fn start() -> Bus {
        let mut bus = Bus {
            daemon: Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--print-address"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .expect("dbus-daemon"),
            address: String::new(),
        };
        let mut said = BufReader::new(bus.daemon.stdout.take().expect("its address"));
        said.read_line(&mut bus.address).expect("its address");
        bus.address.truncate(bus.address.trim_end().len());
        bus
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}
