//! The program as a release builds it. The Camera's portal library turns on zbus's `tokio` for
//! everything that is built together (here the dev-dependency does), and then a call is answered
//! only while some thread is inside `zbus::block_on`. Linux only, like the program.
#![cfg(target_os = "linux")]

mod bus;

use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use bus::Bus;
use tempfile::TempDir;

const NAME: &str = "org.pikkoos.Ringer1";
const PATH: &str = "/org/pikkoos/Ringer1";

/// The ringer, stopped with the test however it ends.
struct Program(Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn it_answers_without_a_system_bus() {
    let bus = Bus::start();
    let home = TempDir::new().unwrap();
    let _ringer = Program(
        Command::new(env!("CARGO_BIN_EXE_pikko-ringer"))
            .env("DBUS_SESSION_BUS_ADDRESS", &bus.address)
            .env(
                "DBUS_SYSTEM_BUS_ADDRESS",
                format!("unix:path={}/none", home.path().display()),
            )
            .env("XDG_DATA_HOME", home.path())
            .stdin(Stdio::null())
            .spawn()
            .expect("pikko-ringer"),
    );
    let said: zbus::Result<String> = zbus::block_on(async {
        let conn = zbus::connection::Builder::address(bus.address.as_str())
            .method_timeout(Duration::from_secs(5))
            .build()
            .await?;
        let began = Instant::now();
        loop {
            let reply = conn
                .call_method(Some(NAME), PATH, Some(NAME), "Ringing", &())
                .await;
            match reply {
                // It isn't on the bus yet.
                Err(zbus::Error::FDO(why))
                    if matches!(*why, zbus::fdo::Error::ServiceUnknown(_))
                        && began.elapsed() < Duration::from_secs(10) =>
                {
                    sleep(Duration::from_millis(50));
                }
                reply => return reply?.body().deserialize(),
            }
        }
    });
    let said = said.expect("an answer within five seconds");
    assert!(said.contains(r#""rings":[]"#), "{said}");
}
