//! How long the desktop and the lock screen wait for the ringer: a change is on the ringer's disk
//! before it is answered, and a disk can be slow. On a bus of its own (`dbus-daemon`, as on every
//! Linux desktop). Linux only.
#![cfg(target_os = "linux")]

mod bus;

use std::env;
use std::sync::mpsc::channel;
use std::thread;
use std::time::{Duration, Instant};

use bus::Bus;
use pikko_bridge::{Call, RingAnswer};
use pikko_ringer::client;

/// A ringer that takes three seconds for everything.
struct Slow;

/// Three seconds that don't hold up zbus's thread, which the client shares with it here. The
/// ringer's own changes wait for the disk in the same way.
async fn slowly() {
    let (tell, over) = async_channel::bounded(1);
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(3));
        tell.send_blocking(())
    });
    let _ = over.recv().await;
}

#[zbus::interface(name = "org.pikkoos.Ringer1")]
impl Slow {
    async fn answer(&self, _ring: u32, _how: &str) {
        slowly().await;
    }

    async fn name(&self, _ring: u32) -> String {
        slowly().await;
        "Rice".to_owned()
    }
}

#[test]
fn a_change_is_waited_for_and_a_question_is_not() {
    let bus = Bus::start();
    // SAFETY: the only test in this file, and nothing else runs yet.
    unsafe { env::set_var("DBUS_SESSION_BUS_ADDRESS", &bus.address) };
    // The ringer answers on a thread of its own, as in its own program.
    let (tell, ready) = channel();
    thread::spawn(move || {
        zbus::block_on(async {
            let serving = zbus::connection::Builder::session()
                .name("org.pikkoos.Ringer1")
                .serve_at("/org/pikkoos/Ringer1", Slow)
                .build()
                .await;
            let _ = tell.send(serving.is_ok());
            std::future::pending::<()>().await;
        });
    });
    assert_eq!(ready.recv(), Ok(true), "the ringer is on the bus");

    let began = Instant::now();
    let stop = Call::RingerAnswer {
        id: 1,
        answer: RingAnswer::Stop,
    };
    assert_eq!(zbus::block_on(client::take("test", stop)), Ok(()));
    assert!(began.elapsed() >= Duration::from_secs(3), "it was answered");

    let began = Instant::now();
    assert_eq!(zbus::block_on(client::name(1)), None);
    assert!(began.elapsed() < Duration::from_secs(3), "it gave up");
}
