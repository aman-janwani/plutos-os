//! The helper protocol, end to end. agentd starts the helper as its own
//! child and talks over a socket pair; here RemoteHelper talks to an
//! in-process server backed by FakeHelper, or to small stand-in children.
//! Nothing real is touched.

use std::os::unix::net::UnixStream as StdStream;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pikko_agent::computer::{
    BarState, Button, Capture, ChildLauncher, ComputerAction, Dir, Element, ElementId, Envelope,
    FakeHelper, HelperError, HelperEvent, InputHelper, Launch, Permission, Point, Rect,
    RemoteHelper, Request, Response, Target, serve_connection,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

/// Counts the bytes each thread has live, and the most it ever had, so a test
/// can say how much memory one step needs. Per thread, so tests running side
/// by side don't disturb each other.
struct Counting;

thread_local! {
    static LIVE: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    static PEAK: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

fn track(delta: isize) {
    let _ = LIVE.try_with(|live| {
        live.set(live.get() + delta);
        let _ = PEAK.try_with(|peak| peak.set(peak.get().max(live.get())));
    });
}

// SAFETY: every call goes straight to the system allocator; the counters
// are plain thread-local cells that never allocate.
unsafe impl std::alloc::GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: std::alloc::Layout) -> *mut u8 {
        track(l.size() as isize);
        unsafe { std::alloc::System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: std::alloc::Layout) {
        track(-(l.size() as isize));
        unsafe { std::alloc::System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: std::alloc::Layout, new: usize) -> *mut u8 {
        track(new as isize - l.size() as isize);
        unsafe { std::alloc::System.realloc(p, l, new) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The most memory `f` held at once on this thread beyond what was live when
/// it started, and what it returned (so the result outlives the measuring).
fn peak_bytes<T>(f: impl FnOnce() -> T) -> (isize, T) {
    let base = LIVE.with(std::cell::Cell::get);
    PEAK.with(|p| p.set(base));
    let out = f();
    (PEAK.with(std::cell::Cell::get) - base, out)
}

/// Serves `stream` from FakeHelper on the current runtime.
fn serve_in_process(fake: Arc<FakeHelper>, stream: StdStream) {
    tokio::runtime::Handle::current().spawn(async move {
        stream.set_nonblocking(true).unwrap();
        let stream = UnixStream::from_std(stream).unwrap();
        serve_connection(&*fake, stream).await;
    });
}

/// A "child" that is FakeHelper running in this process.
struct InProcess {
    fake: Arc<FakeHelper>,
    launches: AtomicUsize,
}

impl Launch for InProcess {
    fn launch(&self) -> std::io::Result<(StdStream, Option<std::process::Child>)> {
        self.launches.fetch_add(1, Ordering::SeqCst);
        let (ours, theirs) = StdStream::pair()?;
        serve_in_process(self.fake.clone(), theirs);
        Ok((ours, None))
    }
}

fn in_process(fake: Arc<FakeHelper>) -> (RemoteHelper, Arc<InProcess>) {
    let launcher = Arc::new(InProcess {
        fake,
        launches: AtomicUsize::new(0),
    });
    (
        RemoteHelper::new(Box::new(ArcLaunch(launcher.clone()))),
        launcher,
    )
}

struct ArcLaunch<T>(Arc<T>);
impl<T: Launch> Launch for ArcLaunch<T> {
    fn launch(&self) -> std::io::Result<(StdStream, Option<std::process::Child>)> {
        self.0.launch()
    }
}

fn el(id: &str, role: &str, name: &str) -> Element {
    Element {
        id: ElementId(id.into()),
        role: role.into(),
        name: name.into(),
        frame: Rect {
            x: 10.0,
            y: 20.0,
            width: 30.5,
            height: 40.25,
        },
        secure: role == "AXSecureTextField",
        enabled: true,
        app_bundle: "com.apple.finder".into(),
        window_title: "Downloads".into(),
        default_button: name == "OK",
        default_button_unknown: false,
    }
}

fn cap(bytes: &[u8]) -> Capture {
    Capture {
        png: bytes.to_vec(),
        origin: Point { x: -1440.0, y: 0.0 },
        scale: 2.0,
    }
}

fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only asks whether the process exists.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

#[tokio::test]
async fn every_method_round_trips() {
    let fake = Arc::new(FakeHelper::new());
    let (remote, launcher) = in_process(fake.clone());

    let screens = vec![
        Rect {
            x: 0.0,
            y: 0.0,
            width: 1512.0,
            height: 982.0,
        },
        Rect {
            x: -1440.0,
            y: 0.0,
            width: 1440.0,
            height: 900.0,
        },
    ];
    fake.set_screens(screens.clone());
    let elements = vec![
        el("812:0.1", "AXSecureTextField", ""),
        el("812:0.2", "AXButton", "OK"),
    ];
    // Bytes that aren't text, to prove the image survives the trip unchanged.
    let image: Vec<u8> = (0..=255u8).chain([0, 10, 13, 255]).collect();
    fake.push_step(elements.clone(), cap(&image));
    fake.set_element_at(Some(elements[1].clone()));
    fake.set_focused(Some(elements[0].clone()));
    fake.set_user_active(true);
    fake.push_events(vec![HelperEvent::Pause, HelperEvent::Stop]);

    assert_eq!(remote.screens().await.unwrap(), screens);
    assert_eq!(remote.capture(None).await.unwrap(), cap(&image));
    assert_eq!(
        remote.capture(Some("Downloads")).await.unwrap(),
        cap(&image)
    );
    assert_eq!(remote.elements().await.unwrap(), elements);
    assert_eq!(
        remote.element_at(Point { x: 12.0, y: 22.0 }).await.unwrap(),
        Some(elements[1].clone())
    );
    assert_eq!(remote.focused().await.unwrap(), Some(elements[0].clone()));
    assert!(remote.user_active_since(Instant::now()).await.unwrap());
    fake.set_user_active(false);
    assert!(!remote.user_active_since(Instant::now()).await.unwrap());
    assert_eq!(
        remote.events().await.unwrap(),
        vec![HelperEvent::Pause, HelperEvent::Stop]
    );
    assert_eq!(remote.events().await.unwrap(), vec![]);

    fake.set_element_at(None);
    fake.set_focused(None);
    assert_eq!(
        remote.element_at(Point { x: 1.0, y: 1.0 }).await.unwrap(),
        None
    );
    assert_eq!(remote.focused().await.unwrap(), None);

    let actions = vec![
        ComputerAction::Click {
            target: Target::Element(ElementId("812:0.2".into())),
            button: Button::Left,
            count: 1,
        },
        ComputerAction::Click {
            target: Target::Point(Point { x: 5.5, y: 6.25 }),
            button: Button::Right,
            count: 2,
        },
        ComputerAction::Drag {
            from: Point { x: 1.0, y: 2.0 },
            to: Point { x: 3.0, y: 4.0 },
        },
        ComputerAction::Scroll {
            dir: Dir::Left,
            amount: 7,
            element: Some(ElementId("812:0.2".into())),
        },
        ComputerAction::Scroll {
            dir: Dir::Down,
            amount: 1,
            element: None,
        },
        ComputerAction::Type {
            text: "héllo \"wörld\" 👋".into(),
        },
        ComputerAction::Press {
            combo: "shift+tab".into(),
        },
        ComputerAction::OpenApp {
            name: "Safari".into(),
        },
    ];
    for a in &actions {
        remote.perform(a).await.unwrap();
    }
    assert_eq!(fake.performed(), actions);

    remote.bar(BarState::Working).await.unwrap();
    remote
        .bar(BarState::NeedsYou("This needs you: a password box.".into()))
        .await
        .unwrap();
    remote.bar(BarState::Paused).await.unwrap();
    remote.bar(BarState::Hidden).await.unwrap();
    assert_eq!(
        fake.bar_states(),
        vec![
            BarState::Working,
            BarState::NeedsYou("This needs you: a password box.".into()),
            BarState::Paused,
            BarState::Hidden,
        ]
    );
    // All of that went over one pair: the helper was started once.
    assert_eq!(launcher.launches.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn helper_errors_come_back_unchanged_and_keep_the_helper() {
    let fake = Arc::new(FakeHelper::new());
    let (remote, launcher) = in_process(fake.clone());

    // Nothing queued: the fake's own Failed text must arrive word for word.
    assert_eq!(
        remote.capture(None).await,
        Err(HelperError::Failed(
            "There is nothing on screen to look at.".into()
        ))
    );
    for which in [
        Permission::Accessibility,
        Permission::ScreenRecording,
        Permission::InputMonitoring,
    ] {
        fake.fail_with_permission(which);
        assert_eq!(
            remote.elements().await,
            Err(HelperError::PermissionMissing { which })
        );
        assert_eq!(
            remote
                .perform(&ComputerAction::Press {
                    combo: "enter".into()
                })
                .await,
            Err(HelperError::PermissionMissing { which })
        );
    }
    fake.clear_failure();
    assert_eq!(remote.events().await, Ok(vec![]));
    assert_eq!(
        launcher.launches.load(Ordering::SeqCst),
        1,
        "an error answer is not a broken helper"
    );
}

#[tokio::test]
async fn settings_open_only_through_an_explicit_request() {
    let (remote, _) = in_process(Arc::new(FakeHelper::new()));
    // The fake can't open anything; the request still makes the full trip.
    assert_eq!(
        remote.open_settings(Permission::Accessibility).await,
        Err(HelperError::Failed(
            "I can't open System Settings from here.".into()
        ))
    );
}

#[tokio::test]
async fn a_helper_that_cant_start_is_unreachable() {
    let dir = tempfile::tempdir().unwrap();
    let remote = RemoteHelper::new(Box::new(ChildLauncher::new(
        dir.path().join("no-such-helper"),
    )));
    assert_eq!(remote.screens().await, Err(HelperError::Unreachable));
    assert_eq!(
        remote.events().await,
        Err(HelperError::Unreachable),
        "tries again, still unreachable"
    );
}

#[test]
fn the_helper_is_looked_for_beside_this_program() {
    let launcher = ChildLauncher::beside_this_program().unwrap();
    let want = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .join("pikko-input-helper");
    assert_eq!(launcher.program(), want.as_path());
    assert_eq!(launcher.args(), ["--fd", "3"]);
}

#[tokio::test]
async fn the_child_gets_its_end_of_the_pair_as_fd_3() {
    // A stand-in child that answers one request on fd 3, then exits.
    let script = r#"read line <&3; id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/'); printf '{"id":%s,"kind":"active","value":true}\n' "$id" >&3"#;
    let launcher = ChildLauncher::new("/bin/sh").with_args(["-c", script]);
    let remote = RemoteHelper::new(Box::new(launcher));
    assert_eq!(remote.user_active_since(Instant::now()).await, Ok(true));
}

/// A stand-in child that answers one request on fd 3, then runs `after`.
fn answers_once_then(after: &str) -> ChildLauncher {
    let script = format!(
        r#"read line <&3; id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/'); printf '{{"id":%s,"kind":"active","value":true}}\n' "$id" >&3; {after}"#
    );
    ChildLauncher::new("/bin/sh").with_args(["-c", script.as_str()])
}

#[tokio::test]
async fn letting_go_of_the_helper_lets_it_end_by_itself() {
    // The helper cleans up when agentd hangs up (its PAP socket file, for
    // one): it must get that chance, not a SIGKILL.
    let dir = tempfile::tempdir().unwrap();
    let done = dir.path().join("cleaned-up");
    let remote = RemoteHelper::new(Box::new(answers_once_then(&format!(
        "cat <&3 >/dev/null; touch {}",
        done.display()
    ))));
    assert_eq!(remote.user_active_since(Instant::now()).await, Ok(true));
    let start = std::time::Instant::now();
    drop(remote);
    assert!(
        start.elapsed() < Duration::from_millis(100),
        "letting go waited for the helper"
    );
    let mut ended = false;
    for _ in 0..200 {
        if done.exists() {
            ended = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(ended, "the helper was killed before it saw the hang-up");
}

#[tokio::test]
async fn a_helper_that_ignores_the_hang_up_is_still_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("pid");
    let remote = RemoteHelper::new(Box::new(answers_once_then(&format!(
        "echo $$ > {}; exec 3<&-; sleep 30",
        pid_file.display()
    ))));
    assert_eq!(remote.user_active_since(Instant::now()).await, Ok(true));
    let mut pid = String::new();
    for _ in 0..200 {
        pid = std::fs::read_to_string(&pid_file).unwrap_or_default();
        if pid.ends_with('\n') {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let pid: i32 = pid.trim().parse().unwrap();
    let start = std::time::Instant::now();
    drop(remote);
    assert!(
        start.elapsed() < Duration::from_millis(100),
        "letting go waited for the helper"
    );
    // Killed and reaped after the grace (a zombie still answers signal 0).
    let mut gone = false;
    while start.elapsed() < Duration::from_secs(3) {
        // SAFETY: a signal-0 probe of a pid.
        if unsafe { libc::kill(pid, 0) } == -1 {
            gone = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(gone, "the helper still runs");
}

/// First launch: a real child that holds its end and never answers. Later
/// launches: FakeHelper in process.
struct SilentThenFake {
    fake: Arc<FakeHelper>,
    launches: AtomicUsize,
    silent_pid: Mutex<Option<u32>>,
    held: Mutex<Vec<StdStream>>,
}

impl Launch for SilentThenFake {
    fn launch(&self) -> std::io::Result<(StdStream, Option<std::process::Child>)> {
        let n = self.launches.fetch_add(1, Ordering::SeqCst);
        let (ours, theirs) = StdStream::pair()?;
        if n == 0 {
            let child = std::process::Command::new("/bin/sleep").arg("30").spawn()?;
            *self.silent_pid.lock().unwrap() = Some(child.id());
            self.held.lock().unwrap().push(theirs); // open but silent
            Ok((ours, Some(child)))
        } else {
            serve_in_process(self.fake.clone(), theirs);
            Ok((ours, None))
        }
    }
}

#[tokio::test]
async fn a_silent_helper_times_out_is_killed_and_replaced() {
    let fake = Arc::new(FakeHelper::new());
    fake.set_screens(vec![Rect {
        x: 0.0,
        y: 0.0,
        width: 10.0,
        height: 10.0,
    }]);
    let launcher = Arc::new(SilentThenFake {
        fake,
        launches: AtomicUsize::new(0),
        silent_pid: Mutex::new(None),
        held: Mutex::new(Vec::new()),
    });
    let remote = RemoteHelper::new(Box::new(ArcLaunch(launcher.clone())))
        .with_timeout(Duration::from_millis(200));

    let started = Instant::now();
    assert_eq!(
        remote.screens().await,
        Err(HelperError::Failed(
            "The screen helper took too long to answer.".into()
        ))
    );
    assert!(started.elapsed() < Duration::from_secs(2));
    let pid = launcher
        .silent_pid
        .lock()
        .unwrap()
        .expect("the silent child was started");
    assert!(!alive(pid), "the silent helper was killed");

    // The next call starts a fresh helper; nothing is retried by itself.
    assert_eq!(remote.screens().await.unwrap().len(), 1);
    assert_eq!(launcher.launches.load(Ordering::SeqCst), 2);
}

/// Each launch hands out a pair whose far end does `what`.
struct Scripted {
    launches: AtomicUsize,
    what: fn(usize, StdStream),
}

impl Launch for Scripted {
    fn launch(&self) -> std::io::Result<(StdStream, Option<std::process::Child>)> {
        let n = self.launches.fetch_add(1, Ordering::SeqCst);
        let (ours, theirs) = StdStream::pair()?;
        let what = self.what;
        std::thread::spawn(move || what(n, theirs));
        Ok((ours, None))
    }
}

/// Answers every request with `{"id": <its id>, <body>}`, after `delay`.
fn answer_each(mut s: StdStream, delay: Duration, body: &dyn Fn(&serde_json::Value) -> String) {
    use std::io::{BufRead, Write};
    let mut r = std::io::BufReader::new(s.try_clone().unwrap());
    let mut req = String::new();
    while r.read_line(&mut req).unwrap_or(0) > 0 {
        let v: serde_json::Value = serde_json::from_str(&req).unwrap_or_default();
        std::thread::sleep(delay);
        let line = format!("{{\"id\":{},{}}}\n", v["id"], body(&v));
        if s.write_all(line.as_bytes()).is_err() {
            return;
        }
        req.clear();
    }
}

fn answer_each_request_with(s: StdStream, body: &'static str) {
    answer_each(s, Duration::ZERO, &|_| body.to_string());
}

#[tokio::test]
async fn a_helper_that_hangs_up_is_unreachable_then_replaced() {
    let launcher = Arc::new(Scripted {
        launches: AtomicUsize::new(0),
        what: |n, s| {
            if n == 0 {
                drop(s); // hangs up without answering
            } else {
                answer_each_request_with(s, r#""kind":"events","value":[]"#);
            }
        },
    });
    let remote = RemoteHelper::new(Box::new(ArcLaunch(launcher.clone())));
    assert_eq!(remote.events().await, Err(HelperError::Unreachable));
    assert_eq!(remote.events().await, Ok(vec![]));
    assert_eq!(launcher.launches.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_wrong_sequence_number_is_a_broken_helper() {
    let launcher = Arc::new(Scripted {
        launches: AtomicUsize::new(0),
        what: |n, mut s| {
            if n == 0 {
                // Answers with somebody else's number.
                use std::io::{BufRead, Write};
                let mut r = std::io::BufReader::new(s.try_clone().unwrap());
                let mut line = String::new();
                while r.read_line(&mut line).unwrap_or(0) > 0 {
                    let _ = s.write_all(b"{\"id\":999999,\"kind\":\"events\",\"value\":[]}\n");
                    line.clear();
                }
            } else {
                answer_each_request_with(s, r#""kind":"events","value":["pause"]"#);
            }
        },
    });
    let remote = RemoteHelper::new(Box::new(ArcLaunch(launcher.clone())));
    assert_eq!(
        remote.events().await,
        Err(HelperError::Failed(
            "The screen helper sent something I didn't understand.".into()
        ))
    );
    assert_eq!(remote.events().await, Ok(vec![HelperEvent::Pause]));
    assert_eq!(launcher.launches.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn cancelled_call_never_leaks_its_answer_to_the_next() {
    // A slow helper that answers `focused` with one element and `element_at`
    // with another.
    let launcher = Arc::new(Scripted {
        launches: AtomicUsize::new(0),
        what: |_, s| {
            answer_each(s, Duration::from_millis(300), &|req| {
                let id = if req["op"] == "focused" {
                    "focused-password-box"
                } else {
                    "under-the-pointer"
                };
                format!(
                    r#""kind":"element","value":{{"id":"{id}","role":"AXButton","name":"","frame":{{"x":0.0,"y":0.0,"width":1.0,"height":1.0}},"secure":false,"enabled":true,"app_bundle":"a","window_title":"","default_button":false}}"#
                )
            })
        },
    });
    let remote = RemoteHelper::new(Box::new(ArcLaunch(launcher.clone())));
    // The caller gives up on `focused` while its answer is still coming.
    assert!(
        tokio::time::timeout(Duration::from_millis(50), remote.focused())
            .await
            .is_err()
    );
    tokio::time::sleep(Duration::from_millis(400)).await; // the stale answer would be waiting now
    let at = remote
        .element_at(Point { x: 1.0, y: 1.0 })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        at.id,
        ElementId("under-the-pointer".into()),
        "never the cancelled call's answer"
    );
    assert_eq!(
        launcher.launches.load(Ordering::SeqCst),
        2,
        "the interrupted helper was replaced"
    );
}

#[tokio::test]
async fn garbage_or_mismatched_answers_are_refused_and_the_helper_replaced() {
    let launcher = Arc::new(Scripted {
        launches: AtomicUsize::new(0),
        what: |n, s| match n {
            0 => answer_each_request_with(s, r#""kind":"nonsense""#),
            // A valid answer, but for a different question.
            1 => answer_each_request_with(s, r#""kind":"active","value":true"#),
            _ => answer_each_request_with(s, r#""kind":"events","value":["stop"]"#),
        },
    });
    let remote = RemoteHelper::new(Box::new(ArcLaunch(launcher.clone())));
    let garbled =
        HelperError::Failed("The screen helper sent something I didn't understand.".into());
    assert_eq!(remote.events().await, Err(garbled.clone()));
    assert_eq!(remote.elements().await, Err(garbled));
    assert_eq!(remote.events().await, Ok(vec![HelperEvent::Stop]));
    assert_eq!(launcher.launches.load(Ordering::SeqCst), 3);
}

async fn ask(stream: &mut BufReader<UnixStream>, line: &[u8]) -> String {
    stream.get_mut().write_all(line).await.unwrap();
    let mut out = String::new();
    stream.read_line(&mut out).await.unwrap();
    out
}

fn pair_with_server(fake: Arc<FakeHelper>) -> BufReader<UnixStream> {
    let (ours, theirs) = StdStream::pair().unwrap();
    serve_in_process(fake, theirs);
    ours.set_nonblocking(true).unwrap();
    BufReader::new(UnixStream::from_std(ours).unwrap())
}

#[tokio::test]
async fn the_server_answers_a_bad_line_and_keeps_going() {
    let fake = Arc::new(FakeHelper::new());
    fake.set_user_active(true);
    let mut conn = pair_with_server(fake);

    let bad: Envelope<Response> =
        serde_json::from_str(&ask(&mut conn, b"not json\n").await).unwrap();
    assert_eq!(
        bad,
        Envelope {
            id: 0,
            body: Response::Error(HelperError::Failed(
                "The screen helper didn't understand that request.".into()
            ))
        }
    );
    let unknown: Envelope<Response> =
        serde_json::from_str(&ask(&mut conn, b"{\"id\":4,\"op\":\"format_disk\"}\n").await)
            .unwrap();
    assert_eq!(
        unknown.id, 4,
        "the number is echoed even for a request it can't do"
    );
    assert!(matches!(
        unknown.body,
        Response::Error(HelperError::Failed(_))
    ));
    let good: Envelope<Response> = serde_json::from_str(
        &ask(
            &mut conn,
            b"{\"id\":5,\"op\":\"user_active_since\",\"window_ms\":50}\n",
        )
        .await,
    )
    .unwrap();
    assert_eq!(
        good,
        Envelope {
            id: 5,
            body: Response::Active(true)
        }
    );
}

#[tokio::test]
async fn an_oversized_request_is_refused_and_the_connection_closed() {
    let fake = Arc::new(FakeHelper::new());
    let mut conn = pair_with_server(fake.clone());
    let text = "a".repeat(2 * 1024 * 1024);
    let line = serde_json::to_string(&Envelope {
        id: 1,
        body: Request::Perform {
            action: ComputerAction::Type { text },
            pap_seq: None,
        },
    })
    .unwrap();
    // The server may hang up before reading everything; that's fine.
    let _ = conn.get_mut().write_all(line.as_bytes()).await;
    let _ = conn.get_mut().write_all(b"\n").await;
    let mut out = String::new();
    let _ = conn.read_line(&mut out).await;
    let answer: Envelope<Response> = serde_json::from_str(&out).unwrap();
    assert_eq!(
        answer.body,
        Response::Error(HelperError::Failed("That request was too big.".into()))
    );
    let mut rest = String::new();
    assert_eq!(
        conn.read_line(&mut rest).await.unwrap_or(0),
        0,
        "the connection is closed"
    );
    assert!(fake.performed().is_empty(), "nothing was typed");
}

#[test]
fn the_wire_format_is_fixed() {
    // Other processes speak this format, so its shape is pinned here.
    let req = Request::Perform {
        action: ComputerAction::Click {
            target: Target::Point(Point { x: 1.0, y: 2.0 }),
            button: Button::Left,
            count: 2,
        },
        pap_seq: None,
    };
    assert_eq!(
        serde_json::to_string(&Envelope { id: 7, body: req }).unwrap(),
        r#"{"id":7,"op":"perform","action":{"kind":"click","target":{"point":{"x":1.0,"y":2.0}},"button":"left","count":2}}"#
    );
    // Answers carry the request's number, and read back the same.
    let answer = Envelope {
        id: 7,
        body: Response::Element(None),
    };
    let text = serde_json::to_string(&answer).unwrap();
    assert_eq!(text, r#"{"id":7,"kind":"element","value":null}"#);
    assert_eq!(
        serde_json::from_str::<Envelope<Response>>(&text).unwrap(),
        answer
    );
    assert_eq!(
        serde_json::to_string(&Request::Screens).unwrap(),
        r#"{"op":"screens"}"#
    );
    assert_eq!(
        serde_json::to_string(&Request::OpenSettings {
            which: Permission::ScreenRecording
        })
        .unwrap(),
        r#"{"op":"open_settings","which":"screen_recording"}"#
    );
    assert_eq!(
        serde_json::to_string(&Response::Error(HelperError::PermissionMissing {
            which: Permission::Accessibility
        }))
        .unwrap(),
        r#"{"kind":"error","value":{"error":"permission_missing","detail":{"which":"accessibility"}}}"#
    );
    assert_eq!(
        serde_json::to_string(&Request::Bar {
            state: BarState::NeedsYou("x".into())
        })
        .unwrap(),
        r#"{"op":"bar","state":{"state":"needs_you","text":"x"}}"#
    );
}

#[test]
fn settings_urls_name_the_exact_privacy_pane() {
    assert_eq!(
        Permission::Accessibility.settings_url(),
        "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
    );
    assert_eq!(
        Permission::ScreenRecording.settings_url(),
        "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
    );
    assert_eq!(
        Permission::InputMonitoring.settings_url(),
        "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent"
    );
}

#[test]
fn permission_steps_name_agentd_and_explain_the_terminal() {
    for p in [Permission::Accessibility, Permission::ScreenRecording] {
        let steps = p.how_to_turn_on();
        assert!(
            steps.contains("turn on agentd (the Plutos service)"),
            "{steps}"
        );
        assert!(steps.contains("terminal"), "{steps}");
    }
}

// ---- Task 3: Mac review carry ---------------------------------------------

/// A helper that counts what it is asked and answers `events` after `delay`.
struct Counted {
    launches: AtomicUsize,
    asked: Arc<Vec<AtomicUsize>>,
    delay: Vec<Duration>,
    /// Each far end, kept so the test can see whether the client closed it.
    ends: Mutex<Vec<Arc<StdStream>>>,
}

impl Launch for Counted {
    fn launch(&self) -> std::io::Result<(StdStream, Option<std::process::Child>)> {
        let n = self.launches.fetch_add(1, Ordering::SeqCst);
        let (ours, theirs) = StdStream::pair()?;
        let theirs = Arc::new(theirs);
        self.ends.lock().unwrap().push(theirs.clone());
        let asked = self.asked.clone();
        let delay = self.delay[n.min(self.delay.len() - 1)];
        std::thread::spawn(move || {
            use std::io::{BufRead, Write};
            let mut r = std::io::BufReader::new(theirs.try_clone().unwrap());
            let mut w = theirs.try_clone().unwrap();
            let mut line = String::new();
            while r.read_line(&mut line).unwrap_or(0) > 0 {
                asked[n].fetch_add(1, Ordering::SeqCst);
                let v: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
                std::thread::sleep(delay);
                let answer = format!(
                    "{{\"id\":{},\"kind\":\"events\",\"value\":[\"stop\"]}}\n",
                    v["id"]
                );
                if w.write_all(answer.as_bytes()).is_err() {
                    return;
                }
                line.clear();
            }
        });
        Ok((ours, None))
    }
}

#[tokio::test]
async fn m2_client_timeout_sends_no_second_request_and_cancels() {
    let launcher = Arc::new(Counted {
        launches: AtomicUsize::new(0),
        asked: Arc::new((0..3).map(|_| AtomicUsize::new(0)).collect()),
        delay: vec![Duration::from_millis(500), Duration::ZERO],
        ends: Mutex::new(Vec::new()),
    });
    let remote = RemoteHelper::new(Box::new(ArcLaunch(launcher.clone())))
        .with_timeout(Duration::from_millis(100));

    assert_eq!(
        remote.events().await,
        Err(HelperError::Failed(
            "The screen helper took too long to answer.".into()
        ))
    );
    assert_eq!(
        launcher.asked[0].load(Ordering::SeqCst),
        1,
        "the timed-out request was sent once"
    );
    // Past the slow answer's arrival: nothing more is sent to that helper, and it is cancelled.
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(
        launcher.asked[0].load(Ordering::SeqCst),
        1,
        "no second request to the first helper"
    );
    assert_eq!(
        launcher.launches.load(Ordering::SeqCst),
        1,
        "nothing started a helper by itself"
    );
    // The next call starts a fresh helper; the late answer never reaches it.
    assert_eq!(remote.events().await, Ok(vec![HelperEvent::Stop]));
    assert_eq!(launcher.launches.load(Ordering::SeqCst), 2);
    assert_eq!(launcher.asked[0].load(Ordering::SeqCst), 1);
    assert_eq!(launcher.asked[1].load(Ordering::SeqCst), 1);
    // And that one is kept for the call after.
    assert_eq!(remote.events().await, Ok(vec![HelperEvent::Stop]));
    assert_eq!(launcher.launches.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn typed_text_over_cap_is_refused_in_the_helper() {
    let fake = Arc::new(FakeHelper::new());
    let (remote, _) = in_process(fake.clone());
    let too_much = HelperError::Failed("That's too much to type at once.".into());

    let long = ComputerAction::Type {
        text: "a".repeat(2001),
    };
    assert_eq!(remote.perform(&long).await, Err(too_much.clone()));
    // Counted in characters, not bytes: 2001 of these is 6003 bytes.
    let wide = ComputerAction::Type {
        text: "é".repeat(2001),
    };
    assert_eq!(remote.perform(&wide).await, Err(too_much));
    assert!(fake.performed().is_empty(), "nothing was typed");

    // Exactly at the cap is fine, and the connection stays usable.
    let edge = ComputerAction::Type {
        text: "é".repeat(2000),
    };
    remote.perform(&edge).await.unwrap();
    assert_eq!(fake.performed(), vec![edge]);
    // Other actions are not touched by the cap.
    remote
        .perform(&ComputerAction::Press {
            combo: "tab".into(),
        })
        .await
        .unwrap();
}

#[test]
fn wire_capture_does_not_flatten_the_png_twice() {
    use pikko_agent::computer::helper_protocol::WireCapture;
    let png: Vec<u8> = (0..3_000_000u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    let c = Capture {
        png: png.clone(),
        origin: Point { x: -1440.0, y: 0.0 },
        scale: 2.0,
    };

    // Sending: the line is the PNG's base64 and a little framing, nothing else.
    let owned = c.clone();
    let (sent_peak, line) = peak_bytes(|| {
        let mut out = Vec::new();
        pikko_agent::computer::helper_protocol::write_envelope(
            &mut out,
            &Envelope {
                id: 3,
                body: Response::Capture(WireCapture::from(owned)),
            },
        )
        .unwrap();
        out
    });
    assert!(
        (sent_peak as usize) < png.len() * 3 / 2,
        "sending needed {sent_peak} bytes for a {} byte image",
        png.len()
    );
    let framing = 200;
    assert!(
        line.len() <= png.len() * 4 / 3 + framing + 3,
        "line is {} for a {} byte image",
        line.len(),
        png.len()
    );
    assert!(line.ends_with(b"\n"));

    // The shape is the plain one: no flattened fields next to the kind.
    let head = String::from_utf8_lossy(&line[..60]).to_string();
    assert!(
        head.starts_with(r#"{"id":3,"kind":"capture","value":{"png":""#),
        "{head}"
    );

    // Receiving: parsing and decoding holds the line and the image, not more
    // copies of the text.
    let (peak, got) = peak_bytes(|| {
        let env: Envelope<Response> = serde_json::from_slice(&line).unwrap();
        match env.body {
            Response::Capture(w) => w.into_capture(),
            other => panic!("{other:?}"),
        }
    });
    assert_eq!(got, c);
    assert!(
        (peak as usize) < png.len() * 3 / 2,
        "parsing needed {peak} bytes for a {} byte image",
        png.len()
    );
}

#[tokio::test]
async fn ask_does_not_drop_a_healthy_new_connection_on_mismatch() {
    // First helper answers the wrong kind; the one started after it is fine.
    let launcher = Arc::new(Scripted {
        launches: AtomicUsize::new(0),
        what: |n, s| {
            if n == 0 {
                answer_each_request_with(s, r#""kind":"active","value":true"#);
            } else {
                answer_each_request_with(s, r#""kind":"events","value":["pause"]"#);
            }
        },
    });
    let remote = Arc::new(RemoteHelper::new(Box::new(ArcLaunch(launcher.clone()))));
    assert!(remote.events().await.is_err(), "the mismatch is an error");
    // Two callers at once: neither may drop or replace the healthy new connection.
    let (a, b) = tokio::join!(remote.events(), remote.events());
    assert_eq!(
        (a, b),
        (Ok(vec![HelperEvent::Pause]), Ok(vec![HelperEvent::Pause]))
    );
    assert_eq!(remote.events().await, Ok(vec![HelperEvent::Pause]));
    assert_eq!(
        launcher.launches.load(Ordering::SeqCst),
        2,
        "one bad helper, one good one, kept"
    );
}

// ---- PAP reads (Task 4) ------------------------------------------------------

/// Two real frames: a one-part snapshot of a window with a button, then a
/// diff that renames the button.
fn pap_frames() -> Vec<Vec<u8>> {
    use pap_schema::{Body, encode_frame, pb};
    let snap = pb::Snapshot {
        root: 1,
        nodes: vec![
            pb::Node {
                id: 1,
                role: Some(pb::Role::Window as i32),
                name_ref: Some(1),
                children: Some(pb::IdList { ids: vec![2] }),
                ..pb::Node::default()
            },
            pb::Node {
                id: 2,
                role: Some(pb::Role::Button as i32),
                name_ref: Some(2),
                actions: Some(pb::U32List { values: vec![1] }),
                ..pb::Node::default()
            },
        ],
        new_strings: vec!["Practice Mail".into(), "Send".into()],
        ..pb::Snapshot::default()
    };
    let diff = pb::Diff {
        upserts: vec![pb::Node {
            id: 2,
            name_ref: Some(1),
            ..pb::Node::default()
        }],
        new_strings: vec!["Send now".into()],
        ..pb::Diff::default()
    };
    vec![
        encode_frame(41, 0, &Body::Snapshot(snap)),
        encode_frame(42, 41, &Body::Diff(diff)),
    ]
}

#[tokio::test]
async fn pap_read_round_trips_base64_frames() {
    use pikko_agent::computer::pap::{PapRead, PapScope};
    let fake = Arc::new(FakeHelper::new());
    let frames = pap_frames();
    fake.push_pap(frames.clone());

    // The request line as another process writes it, straight to the server.
    let mut stream = pair_with_server(fake.clone());
    let line = ask(
        &mut stream,
        b"{\"id\":5,\"op\":\"pap_read\",\"since\":null,\"scope\":\"focused\",\"shape\":{}}\n",
    )
    .await;
    let answer: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(answer["id"], 5);
    assert_eq!(answer["kind"], "pap_frames", "{line}");
    let sent: Vec<Vec<u8>> = answer["value"]["frames"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            use base64::Engine;
            base64::engine::general_purpose::STANDARD
                .decode(f.as_str().unwrap())
                .unwrap()
        })
        .collect();
    assert_eq!(sent, frames, "the frames arrive byte for byte");
    for f in &sent {
        pap_schema::decode_frame(f, pap_schema::MAX_PART_BYTES).unwrap();
    }

    // And through RemoteHelper, as agentd reads it.
    let (remote, _) = in_process(fake.clone());
    let req = PapRead {
        keep: true,
        since: Some(41),
        scope: PapScope::App("org.pikkoos.CcPractice".into()),
        shape: pap_tree::Shape::default(),
    };
    let update = remote.pap_read(req.clone()).await.unwrap();
    assert_eq!(update.frames, frames);
    assert_eq!(
        fake.pap_reads().last(),
        Some(&req),
        "the request arrives whole"
    );

    // The wire shape is pinned: other processes speak it.
    assert_eq!(
        serde_json::to_string(&Envelope {
            id: 9,
            body: Request::PapRead {
                since: Some(3),
                scope: PapScope::All,
                shape: pap_tree::Shape {
                    max_lines: None,
                    ..pap_tree::Shape::default()
                },
                keep: true,
            },
        })
        .unwrap(),
        r#"{"id":9,"op":"pap_read","since":3,"scope":"all","shape":{"depth":null,"skip_roles":[],"viewport_only":false,"max_lines":null,"max_children":40}}"#
    );
    // A pure look says so; a line without `keep` still means keep.
    let look = serde_json::to_string(&Envelope {
        id: 9,
        body: Request::PapRead {
            since: None,
            scope: PapScope::All,
            shape: pap_tree::Shape::default(),
            keep: false,
        },
    })
    .unwrap();
    assert!(look.ends_with(r#","keep":false}"#), "{look}");
    let old = r#"{"op":"pap_read","scope":"all"}"#;
    assert!(matches!(
        serde_json::from_str::<Request>(old),
        Ok(Request::PapRead { keep: true, .. })
    ));
    assert_eq!(
        serde_json::to_string(&PapScope::App("x".into())).unwrap(),
        r#"{"app":"x"}"#
    );
}

#[tokio::test]
async fn pap_config_round_trips_and_is_recorded() {
    use pikko_agent::computer::pap::PapConfig;
    let fake = Arc::new(FakeHelper::new());
    let (remote, _) = in_process(fake.clone());
    let c = PapConfig {
        invoke_timeout_ms: 2500,
        settle_ms: 300,
        canvas_fps: 4,
        thin_min_nodes: 7,
        tile_px: 32,
        lesson: false,
        browser_addon: false,
    };
    remote.pap_config(c.clone()).await.unwrap();
    assert_eq!(fake.pap_configs(), vec![c]);
    assert_eq!(
        PapConfig::default(),
        PapConfig {
            invoke_timeout_ms: 2000,
            settle_ms: 150,
            canvas_fps: 5,
            thin_min_nodes: 5,
            tile_px: 64,
            lesson: false,
            browser_addon: false,
        },
        "the [pap] defaults"
    );
}

#[tokio::test]
async fn old_helper_bad_request_says_cant_read_trees() {
    use pikko_agent::computer::pap::{PapConfig, PapRead, PapScope};
    // A helper from before PAP: it can't parse the new requests, so it
    // answers each with its "didn't understand" error.
    let launcher = Arc::new(Scripted {
        launches: AtomicUsize::new(0),
        what: |_, s| {
            answer_each_request_with(
                s,
                r#""kind":"error","value":{"error":"failed","detail":"The screen helper didn't understand that request."}"#,
            )
        },
    });
    let remote = RemoteHelper::new(Box::new(ArcLaunch(launcher.clone())));
    let cant = Err(HelperError::Failed(
        "This helper can't read app trees.".into(),
    ));
    let req = PapRead {
        keep: true,
        since: None,
        scope: PapScope::Focused,
        shape: pap_tree::Shape::default(),
    };
    assert_eq!(remote.pap_read(req).await, cant);
    assert_eq!(
        remote.pap_config(PapConfig::default()).await,
        cant.map(|_: pikko_agent::computer::pap::PapUpdate| ())
    );
    assert_eq!(
        launcher.launches.load(Ordering::SeqCst),
        1,
        "an old helper is not a broken one"
    );
}

#[tokio::test]
async fn default_pap_read_says_cant_read_trees() {
    use pikko_agent::computer::pap::{PapConfig, PapRead, PapScope};

    /// Only the methods every helper must have.
    struct Bare;
    #[async_trait::async_trait]
    impl InputHelper for Bare {
        async fn screens(&self) -> Result<Vec<Rect>, HelperError> {
            Ok(vec![])
        }
        async fn capture(&self, _: Option<&str>) -> Result<Capture, HelperError> {
            Err(HelperError::Unreachable)
        }
        async fn elements(&self) -> Result<Vec<Element>, HelperError> {
            Ok(vec![])
        }
        async fn element_at(&self, _: Point) -> Result<Option<Element>, HelperError> {
            Ok(None)
        }
        async fn focused(&self) -> Result<Option<Element>, HelperError> {
            Ok(None)
        }
        async fn perform(&self, _: &ComputerAction) -> Result<(), HelperError> {
            Ok(())
        }
        async fn user_active_since(&self, _: Instant) -> Result<bool, HelperError> {
            Ok(false)
        }
        async fn bar(&self, _: BarState) -> Result<(), HelperError> {
            Ok(())
        }
        async fn events(&self) -> Result<Vec<HelperEvent>, HelperError> {
            Ok(vec![])
        }
    }
    let cant = HelperError::Failed("This helper can't read app trees.".into());
    let req = PapRead {
        keep: true,
        since: None,
        scope: PapScope::All,
        shape: pap_tree::Shape::default(),
    };
    assert_eq!(Bare.pap_read(req).await, Err(cant.clone()));
    assert_eq!(
        Bare.pap_config(PapConfig::default()).await,
        Err(cant.clone())
    );
    // A FakeHelper with nothing pushed answers the same, so a session test
    // can stand for an old helper.
    let fake = FakeHelper::new();
    let req = PapRead {
        keep: true,
        since: None,
        scope: PapScope::All,
        shape: pap_tree::Shape::default(),
    };
    assert_eq!(fake.pap_read(req).await, Err(cant));
}

#[tokio::test]
async fn perform_carries_the_seq_of_the_tree_the_model_saw() {
    let fake = Arc::new(FakeHelper::new());
    let (remote, _) = in_process(fake.clone());
    let click = ComputerAction::Click {
        target: Target::Element(ElementId("[save]".into())),
        button: Button::Left,
        count: 1,
    };
    remote.perform_seen(&click, Some(42)).await.unwrap();
    remote.perform(&click).await.unwrap();
    assert_eq!(fake.performed(), vec![click.clone(), click.clone()]);
    assert_eq!(fake.perform_seqs(), vec![Some(42), None]);

    // On the wire: present when known, left out otherwise, so an older
    // caller's request (no pap_seq) still reads.
    let with = Request::Perform {
        action: ComputerAction::Look { window: None },
        pap_seq: Some(42),
    };
    let text = serde_json::to_string(&with).unwrap();
    assert!(text.ends_with(r#","pap_seq":42}"#), "{text}");
    let old: Request =
        serde_json::from_str(r#"{"op":"perform","action":{"kind":"look"}}"#).unwrap();
    assert_eq!(
        old,
        Request::Perform {
            action: ComputerAction::Look { window: None },
            pap_seq: None,
        }
    );
}

#[tokio::test]
async fn pap_invoke_round_trips_and_is_recorded() {
    use pikko_agent::computer::bench::Fallback;
    use pikko_agent::computer::pap::{PapInvoke, PapInvokeOutcome};
    let fake = Arc::new(FakeHelper::new());
    let (remote, _) = in_process(fake.clone());
    let inv = PapInvoke {
        node: Some(70_213),
        action: "sheet.insert_row".into(),
        params: serde_json::json!({ "above": 3 }),
        change_id: uuid::Uuid::new_v4(),
        pap_seq: 41,
        risk: pap_tree::Risk::Change,
        wait_for: Some("settled 150".into()),
        timeout_ms: 2000,
        press_unchecked: false,
    };
    // With nothing scripted, the fake answers done.
    assert_eq!(
        remote.pap_invoke(inv.clone()).await,
        Ok(PapInvokeOutcome::Done {
            result_seq: 0,
            undo_token: None
        })
    );
    for out in [
        PapInvokeOutcome::Done {
            result_seq: 7,
            undo_token: Some(vec![0, 255, 9]),
        },
        PapInvokeOutcome::Refused("late".into()),
        PapInvokeOutcome::Failed("no".into()),
        PapInvokeOutcome::FellBack(Fallback::Shortcut),
        PapInvokeOutcome::HandOver("yours".into()),
        PapInvokeOutcome::Paused,
        PapInvokeOutcome::Gone,
    ] {
        fake.push_invoke(Ok(out.clone()));
        assert_eq!(remote.pap_invoke(inv.clone()).await, Ok(out));
    }
    assert_eq!(fake.invokes().len(), 8);
    assert_eq!(fake.invokes()[0], inv, "the request arrives whole");

    // The wire shape is pinned: other processes speak it.
    let line = serde_json::to_string(&Envelope {
        id: 3,
        body: Request::PapInvoke {
            invoke: PapInvoke {
                node: None,
                action: "notes.new".into(),
                params: serde_json::json!({}),
                change_id: uuid::Uuid::nil(),
                pap_seq: 9,
                risk: pap_tree::Risk::Send,
                wait_for: None,
                timeout_ms: 2000,
                press_unchecked: false,
            },
        },
    })
    .unwrap();
    assert_eq!(
        line,
        r#"{"id":3,"op":"pap_invoke","invoke":{"node":null,"action":"notes.new","params":{},"change_id":"00000000-0000-0000-0000-000000000000","pap_seq":9,"risk":"send","wait_for":null,"timeout_ms":2000}}"#
    );
    // A request without the judged tree and risk isn't one: nothing is done.
    let old = r#"{"id":3,"op":"pap_invoke","invoke":{"node":5,"action":"press","params":{},"change_id":"00000000-0000-0000-0000-000000000000","timeout_ms":2000}}"#;
    assert!(serde_json::from_str::<Envelope<Request>>(old).is_err());
    assert_eq!(
        serde_json::to_string(&Response::PapInvoked(PapInvokeOutcome::FellBack(
            Fallback::Point
        )))
        .unwrap(),
        r#"{"kind":"pap_invoked","value":{"fell_back":"point"}}"#
    );
}

#[tokio::test]
async fn old_helper_says_it_cant_use_named_actions() {
    use pikko_agent::computer::pap::{CANT_INVOKE, PapInvoke};
    let launcher = Arc::new(Scripted {
        launches: AtomicUsize::new(0),
        what: |_, s| {
            answer_each_request_with(
                s,
                r#""kind":"error","value":{"error":"failed","detail":"The screen helper didn't understand that request."}"#,
            )
        },
    });
    let remote = RemoteHelper::new(Box::new(ArcLaunch(launcher.clone())));
    let inv = PapInvoke {
        node: Some(5),
        action: "press".into(),
        params: serde_json::json!({}),
        change_id: uuid::Uuid::new_v4(),
        pap_seq: 1,
        risk: pap_tree::Risk::Read,
        wait_for: None,
        timeout_ms: 2000,
        press_unchecked: false,
    };
    assert_eq!(
        remote.pap_invoke(inv).await,
        Err(HelperError::Failed(CANT_INVOKE.into()))
    );
    assert_eq!(CANT_INVOKE, "This helper can't use apps' named actions.");
    assert_eq!(launcher.launches.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn agentd_waits_for_an_invoke_past_the_helpers_last_input() {
    use pikko_agent::computer::pap::{
        INVOKE_ANSWER_WITHIN, INVOKE_INPUT_BY, MAX_INVOKE_TIMEOUT_MS, PapInvoke, PapInvokeOutcome,
    };
    // The app's longest wait, then the helper's checks, then input that
    // starts no later than INVOKE_INPUT_BY, all inside agentd's wait.
    let longest = Duration::from_millis(u64::from(MAX_INVOKE_TIMEOUT_MS));
    assert!(INVOKE_INPUT_BY >= longest + Duration::from_secs(1));
    assert!(INVOKE_ANSWER_WITHIN >= INVOKE_INPUT_BY + Duration::from_secs(5));
    assert!(INVOKE_ANSWER_WITHIN > RemoteHelper::DEFAULT_TIMEOUT);
    // A helper that answers each request after 300 ms: too slow for an
    // ordinary request with a 100 ms limit, in time for an invoke.
    let launcher = Arc::new(Scripted {
        launches: AtomicUsize::new(0),
        what: |_, s| {
            answer_each(s, Duration::from_millis(300), &|_| {
                r#""kind":"pap_invoked","value":"gone""#.to_string()
            })
        },
    });
    let remote = RemoteHelper::new(Box::new(ArcLaunch(launcher.clone())))
        .with_timeout(Duration::from_millis(100));
    let inv = PapInvoke {
        node: Some(5),
        action: "press".into(),
        params: serde_json::json!({}),
        change_id: uuid::Uuid::new_v4(),
        pap_seq: 1,
        risk: pap_tree::Risk::Read,
        wait_for: None,
        timeout_ms: 2000,
        press_unchecked: false,
    };
    assert_eq!(remote.pap_invoke(inv).await, Ok(PapInvokeOutcome::Gone));
    assert!(
        remote.events().await.is_err(),
        "an ordinary request is slow"
    );
}

#[tokio::test]
async fn pap_wait_round_trips_and_is_recorded() {
    use pap_tree::{CANT_WAIT, WaitOutcome};
    let fake = Arc::new(FakeHelper::new());
    let (remote, _) = in_process(fake.clone());
    // With nothing scripted, the fake answers true at once.
    assert_eq!(
        remote
            .pap_wait("settled 150", Duration::from_millis(1000))
            .await,
        Ok(WaitOutcome::True {
            after_ms: 0,
            idle: None
        })
    );
    fake.push_wait(Ok(WaitOutcome::True {
        after_ms: 40,
        idle: None,
    }));
    fake.push_wait(Ok(WaitOutcome::TimedOut));
    fake.push_wait(Err(HelperError::Failed(CANT_WAIT.into())));
    assert_eq!(
        remote
            .pap_wait("node save enabled", Duration::from_millis(800))
            .await,
        Ok(WaitOutcome::True {
            after_ms: 40,
            idle: None
        })
    );
    assert_eq!(
        remote.pap_wait("gone #4", Duration::from_secs(2)).await,
        Ok(WaitOutcome::TimedOut)
    );
    assert_eq!(
        remote.pap_wait("wait a bit", Duration::from_secs(2)).await,
        Err(HelperError::Failed("I can't wait for that.".into())),
        "a bad condition is refused in words"
    );
    assert_eq!(
        fake.pap_waits(),
        vec![
            ("settled 150".to_string(), Duration::from_millis(1000)),
            ("node save enabled".to_string(), Duration::from_millis(800)),
            ("gone #4".to_string(), Duration::from_secs(2)),
            ("wait a bit".to_string(), Duration::from_secs(2)),
        ]
    );

    // The wire shape is pinned: other processes speak it.
    let line = serde_json::to_string(&Envelope {
        id: 3,
        body: Request::PapWait {
            cond: "settled 150".into(),
            timeout_ms: 1000,
        },
    })
    .unwrap();
    assert_eq!(
        line,
        r#"{"id":3,"op":"pap_wait","cond":"settled 150","timeout_ms":1000}"#
    );
    assert_eq!(
        serde_json::to_string(&Response::PapWaited {
            outcome: WaitOutcome::True {
                after_ms: 40,
                idle: None
            }
        })
        .unwrap(),
        r#"{"kind":"pap_waited","value":{"outcome":{"true":{"after_ms":40}}}}"#
    );
    assert_eq!(
        serde_json::to_string(&Response::PapWaited {
            outcome: WaitOutcome::TimedOut
        })
        .unwrap(),
        r#"{"kind":"pap_waited","value":{"outcome":"timed_out"}}"#
    );
}

#[tokio::test]
async fn old_helper_says_it_cant_wait() {
    use pikko_agent::computer::pap::wire::CANT_WAIT_HERE;
    let launcher = Arc::new(Scripted {
        launches: AtomicUsize::new(0),
        what: |_, s| {
            answer_each_request_with(
                s,
                r#""kind":"error","value":{"error":"failed","detail":"The screen helper didn't understand that request."}"#,
            )
        },
    });
    let remote = RemoteHelper::new(Box::new(ArcLaunch(launcher.clone())));
    assert_eq!(
        remote.pap_wait("settled 150", Duration::from_secs(1)).await,
        Err(HelperError::Failed(CANT_WAIT_HERE.into()))
    );
    assert_eq!(CANT_WAIT_HERE, "This helper can't wait for the screen.");
    assert_eq!(
        launcher.launches.load(Ordering::SeqCst),
        1,
        "an old helper is not a broken one"
    );
}

#[tokio::test]
async fn agentd_waits_as_long_as_the_wait_asked_for() {
    use pap_tree::WaitOutcome;
    use pikko_agent::computer::pap::wire::MAX_WAIT_MS;
    // A helper that answers each request after 300 ms: too slow for an
    // ordinary request with a 100 ms limit, in time for a 1 s wait.
    let launcher = Arc::new(Scripted {
        launches: AtomicUsize::new(0),
        what: |_, s| {
            answer_each(s, Duration::from_millis(300), &|_| {
                r#""kind":"pap_waited","value":{"outcome":"timed_out"}"#.to_string()
            })
        },
    });
    let remote = RemoteHelper::new(Box::new(ArcLaunch(launcher.clone())))
        .with_timeout(Duration::from_millis(100));
    assert_eq!(
        remote.pap_wait("settled 150", Duration::from_secs(1)).await,
        Ok(WaitOutcome::TimedOut)
    );
    assert!(
        remote.events().await.is_err(),
        "an ordinary request is slow"
    );
    // The longest wait sent is the helper's own bound.
    assert_eq!(MAX_WAIT_MS, 10_000);
}

#[tokio::test]
async fn default_pap_wait_says_it_cant() {
    use pikko_agent::computer::pap::wire::CANT_WAIT_HERE;
    struct Bare;
    #[async_trait::async_trait]
    impl InputHelper for Bare {
        async fn screens(&self) -> Result<Vec<Rect>, HelperError> {
            Ok(vec![])
        }
        async fn capture(&self, _: Option<&str>) -> Result<Capture, HelperError> {
            Err(HelperError::Unreachable)
        }
        async fn elements(&self) -> Result<Vec<Element>, HelperError> {
            Ok(vec![])
        }
        async fn element_at(&self, _: Point) -> Result<Option<Element>, HelperError> {
            Ok(None)
        }
        async fn focused(&self) -> Result<Option<Element>, HelperError> {
            Ok(None)
        }
        async fn perform(&self, _: &ComputerAction) -> Result<(), HelperError> {
            Ok(())
        }
        async fn user_active_since(&self, _: Instant) -> Result<bool, HelperError> {
            Ok(false)
        }
        async fn bar(&self, _: BarState) -> Result<(), HelperError> {
            Ok(())
        }
        async fn events(&self) -> Result<Vec<HelperEvent>, HelperError> {
            Ok(vec![])
        }
    }
    assert_eq!(
        Bare.pap_wait("settled 150", Duration::from_secs(1)).await,
        Err(HelperError::Failed(CANT_WAIT_HERE.into()))
    );
}

#[test]
fn the_longest_wait_is_one_number() {
    use pikko_agent::computer::pap::load_pap_settings;
    use pikko_agent::computer::pap::wire::MAX_WAIT_MS;
    let at = |v: u64| load_pap_settings(&format!("[pap]\nsettle_max_ms = {v}\n")).settle_max_ms;
    assert_eq!(at(u64::from(MAX_WAIT_MS)), MAX_WAIT_MS);
    assert_eq!(at(u64::from(MAX_WAIT_MS) + 1), 1000, "past it: the default");
}

/// ADR-0040: a lesson needs a helper that confirms it (it then refuses the
/// assistant's own input). An older helper answers a lesson's config with
/// a plain Done: no lesson is started.
#[tokio::test]
async fn an_older_helper_cant_start_a_lesson() {
    use pikko_agent::computer::pap::PapConfig;
    use pikko_agent::computer::pap::wire::NO_LESSON_HERE;
    let lesson = PapConfig {
        lesson: true,
        ..PapConfig::default()
    };
    let launcher = Arc::new(Scripted {
        launches: AtomicUsize::new(0),
        what: |_, s| answer_each_request_with(s, r#""kind":"done""#),
    });
    let remote = RemoteHelper::new(Box::new(ArcLaunch(launcher.clone())));
    assert_eq!(
        remote.pap_config(lesson.clone()).await,
        Err(HelperError::Failed(NO_LESSON_HERE.into()))
    );
    // An ordinary session's config is as before.
    assert_eq!(remote.pap_config(PapConfig::default()).await, Ok(()));
    // Today's helper confirms it.
    let fake = Arc::new(FakeHelper::new());
    let (remote, _) = in_process(fake.clone());
    assert_eq!(remote.pap_config(lesson).await, Ok(()));
    assert!(fake.in_lesson());
}

/// ADR-0040: a lesson's config that agentd gave up on (the call was
/// cancelled, so whether the helper took the flag is unknown) takes the
/// helper with it: the child is killed, and the next call starts a new one.
#[tokio::test]
async fn a_cancelled_lesson_config_kills_the_helper() {
    use pikko_agent::computer::pap::PapConfig;
    let launcher = Arc::new(SilentThenFake {
        fake: Arc::new(FakeHelper::new()),
        launches: AtomicUsize::new(0),
        silent_pid: Mutex::new(None),
        held: Mutex::new(Vec::new()),
    });
    let remote = RemoteHelper::new(Box::new(ArcLaunch(launcher.clone())));
    let lesson = PapConfig {
        lesson: true,
        ..PapConfig::default()
    };
    assert!(
        tokio::time::timeout(Duration::from_millis(100), remote.pap_config(lesson))
            .await
            .is_err(),
        "the call is given up on"
    );
    let pid = launcher
        .silent_pid
        .lock()
        .unwrap()
        .expect("the child was started");
    let start = std::time::Instant::now();
    while alive(pid) && start.elapsed() < Duration::from_secs(3) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(!alive(pid), "the helper that may hold the flag was killed");
    // The next call starts a new helper, without the flag.
    assert_eq!(remote.pap_config(PapConfig::default()).await, Ok(()));
    assert_eq!(launcher.launches.load(Ordering::SeqCst), 2);
}
