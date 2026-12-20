//! `pikko-ringer`: keeps the alarms and timers and makes them ring. Started with the session by
//! `pikko-ringer.service`, and again by the bus when someone calls it.

use std::env;
use std::future::pending;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::thread;
use std::time::Duration;

use futures_util::stream::StreamExt;
use pikko_ringer::service::{Desk, Ringer, Wake, serve};
use pikko_ringer::sound::{Sound, Tools, Want};
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use signal_hook::iterator::Signals;
use zbus::message::Type;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, MatchRule, MessageStream};

const CHIME: &str = "/usr/share/pikko/sounds/chime.wav";
/// How long to wait before the system bus is tried again.
const TRY_AGAIN: Duration = Duration::from_secs(30);

fn main() -> ExitCode {
    let Some(data) = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
    else {
        eprintln!("pikko-ringer: no home folder");
        return ExitCode::FAILURE;
    };
    let dir = data.join("pikko/clock");
    let (wake, woken) = channel();
    if let Err(e) = quit_when_asked(wake.clone()) {
        eprintln!("pikko-ringer: {e}");
        return ExitCode::FAILURE;
    }
    let desk = Arc::new(Desk::open(dir.clone(), wake.clone()));
    let emitter = match answer(desk.clone()) {
        Ok(emitter) => emitter,
        Err(e) => {
            eprintln!("pikko-ringer: can't answer on the session bus: {e}");
            return ExitCode::FAILURE;
        }
    };
    look_after_sleep(wake);
    let sound = Sound::start(tools(), dir);
    let code = loop {
        let look = desk.look();
        sound.want(look.want);
        if look.changed
            && let Err(e) = zbus::block_on(Ringer::changed(&emitter))
        {
            // Nobody could stop what rings. Starting again finds a new bus, if there is one.
            eprintln!("pikko-ringer: the session bus is gone: {e}");
            break ExitCode::FAILURE;
        }
        desk.save();
        // The next look is enough for everyone who has asked for one until then.
        let first = woken.recv_timeout(look.wait).into_iter();
        let got: Vec<Wake> = first.chain(woken.try_iter()).collect();
        if got.contains(&Wake::Quit) {
            break ExitCode::SUCCESS;
        }
        if got.contains(&Wake::Hear) {
            sound.want(Want::Sample);
        }
    };
    // This stops the chime and puts the sound level back.
    drop(sound);
    desk.save_and_wait();
    code
}

fn tools() -> Tools {
    let program = |name: &str| {
        #[cfg(feature = "test-hooks")]
        if let Some(dir) = env::var_os("PIKKO_TEST_AUDIO_BIN").filter(|d| !d.is_empty()) {
            return PathBuf::from(dir).join(name);
        }
        PathBuf::from("/usr/bin").join(name)
    };
    Tools {
        play: program("pw-play"),
        ctl: program("wpctl"),
        dump: program("pw-dump"),
        chime: PathBuf::from(CHIME),
    }
}

fn quit_when_asked(wake: Sender<Wake>) -> std::io::Result<()> {
    let mut signals = Signals::new([SIGTERM, SIGINT, SIGHUP])?;
    thread::Builder::new()
        .name("ringer-signals".to_owned())
        .spawn(move || {
            for _ in signals.forever() {
                let _ = wake.send(Wake::Quit);
            }
        })?;
    Ok(())
}

/// Answers on a thread that never leaves `block_on`. A release is built together with the Camera,
/// whose ashpd turns on zbus's `tokio` for everything: then a call is answered only while some
/// thread is in there.
fn answer(desk: Arc<Desk>) -> zbus::Result<SignalEmitter<'static>> {
    let (tell, told) = channel();
    thread::Builder::new()
        .name("ringer-bus".to_owned())
        .spawn(move || {
            zbus::block_on(async {
                let _ = tell.send(serve(desk).await);
                pending::<()>().await;
            });
        })?;
    told.recv()
        .unwrap_or_else(|e| Err(zbus::Error::Failure(e.to_string())))
}

/// The wait doesn't count time asleep, so the clock is looked at as soon as the computer wakes.
fn look_after_sleep(wake: Sender<Wake>) {
    let run = move || {
        loop {
            // Without a system bus it still looks once a minute.
            let _ = zbus::block_on(follow_sleep(&wake));
            thread::sleep(TRY_AGAIN);
        }
    };
    if let Err(e) = thread::Builder::new()
        .name("ringer-sleep".to_owned())
        .spawn(run)
    {
        eprintln!("pikko-ringer: {e}");
    }
}

async fn follow_sleep(wake: &Sender<Wake>) -> zbus::Result<()> {
    let conn = Connection::system().await?;
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.login1")
        .interface("org.freedesktop.login1.Manager")
        .member("PrepareForSleep")
        .build()?;
    let mut signals = MessageStream::for_match_rule(rule, &conn, None).await?;
    while let Some(signal) = signals.next().await {
        if let Ok(false) = signal?.body().deserialize::<bool>() {
            let _ = wake.send(Wake::Look);
        }
    }
    Ok(())
}
