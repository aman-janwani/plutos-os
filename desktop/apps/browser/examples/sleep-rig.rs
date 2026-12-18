//! The sleep rig (test only, never packaged): a window of tabs that sleep,
//! for `desktop/docker/cc-tests/t_browser_mem.sh`, until the browser's own
//! tabs (Task 45c) take `pikko_browser::sleep` in.
//!
//! Its tabs are real WebKit views in the browser's page context
//! (`sleep::page_context`, with its memory limit and our web process
//! extension from `SLEEP_RIG_EXTENSIONS`). What it does with them is what
//! 45c's tabs will do: a `sleep::TabWatch` per view, the core's
//! `SleepPolicy` on every tick and tab change, `memory_use` on every memory
//! report, `same_site` before ending a process. It names its process
//! `pikko-browser`, so `pikko-mem` counts it as the Browser group.
//!
//! `SLEEP_RIG_DIR` holds `cmd` (a FIFO the test writes lines to) and
//! `state.json` (written after every change). Commands:
//! - `open URL`: a new tab at the front;
//! - `go ID URL`: load URL in an awake tab;
//! - `back ID`, `reload ID`: go back, or reload (the chrome's buttons);
//! - `front ID`: bring a tab to the front, waking it when it sleeps;
//! - `sleep ID`: put a tab to sleep as the policy does (asking it first);
//! - `end ID`: end an awake tab's web process outright (to see what WebKit
//!   shares between tabs);
//! - `probe ID`: read the words and the first link of the tab's page (in a
//!   script world of its own) into the state's `probe`;
//! - `advance MS`: move the rig's clock on (for the 10-minute rule);
//! - `tick`: run the policy now;
//! - `quit`.
//!
//! `SLEEP_RIG_TICK_MS` changes how often the policy runs (default
//! `sleep::TICK`). `SLEEP_RIG_MOCK_CAPTURE=1` gives pages WebKit's mock camera
//! and microphone and allows them when asked.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gtk4::prelude::*;
use gtk4::{gio, glib};
use pikko_browser::sleep::{self, Note, Outcome, SleptTab, TabWatch};
use pikko_browser_core::sleep::{MemoryUse, memory_use, same_site};
use pikko_browser_core::{SleepPolicy, TabId, TabState, read_memory};
use serde_json::json;
use webkit6::prelude::*;
use webkit6::{
    BackForwardListItem, NetworkSession, UserMediaPermissionRequest, WebContext, WebView,
};

struct Tab {
    id: u32,
    view: Option<WebView>,
    watch: Option<TabWatch>,
    slept: Option<SleptTab>,
    last_shown_ms: u64,
    note: Option<Note>,
    stopped: bool,
    probe: String,
}

struct Rig {
    dir: PathBuf,
    tabs: Vec<Tab>,
    front: u32,
    next_id: u32,
    start: Instant,
    offset_ms: u64,
    seq: u64,
    ticks: u64,
    slept: u64,
    mock_capture: bool,
    stack: gtk4::Stack,
    note: gtk4::Label,
    context: WebContext,
    session: NetworkSession,
    policy: SleepPolicy,
}

type Shared = Rc<RefCell<Rig>>;

fn uris(items: Vec<BackForwardListItem>) -> Vec<String> {
    items
        .iter()
        .filter_map(|i| i.uri().map(|u| u.to_string()))
        .collect()
}

impl Rig {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX) + self.offset_ms
    }

    fn tab(&mut self, id: u32) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    fn state_of(&self, t: &Tab) -> TabState {
        let front = t.id == self.front;
        let shown = if front {
            self.now_ms()
        } else {
            t.last_shown_ms
        };
        match (&t.view, &t.watch) {
            (Some(_), Some(w)) => w.state(TabId(t.id), front, shown),
            _ => TabState {
                id: TabId(t.id),
                awake: false,
                front,
                last_shown_ms: shown,
                playing: false,
                assistant: false,
                asks_before_close: false,
                capturing: false,
                uploading: false,
                typed: false,
                pinned: false,
                paired: false,
            },
        }
    }

    fn states(&self) -> Vec<TabState> {
        self.tabs.iter().map(|t| self.state_of(t)).collect()
    }

    /// Another awake tab may share this one's process (its site's workers).
    fn shares_process(&self, id: u32) -> bool {
        let url_of = |t: &Tab| {
            t.view
                .as_ref()
                .and_then(|v| v.uri())
                .map(|u| u.to_string())
                .unwrap_or_default()
        };
        let Some(me) = self.tabs.iter().find(|t| t.id == id).map(url_of) else {
            return false;
        };
        self.tabs
            .iter()
            .filter(|t| t.id != id && t.view.is_some())
            .any(|t| same_site(&me, &url_of(t)))
    }

    fn write_state(&self) {
        let memory = read_memory(Path::new("/proc"));
        let tabs: Vec<_> = self
            .tabs
            .iter()
            .map(|t| {
                let (url, title, back, forward) = match &t.view {
                    Some(v) => {
                        let list = v.back_forward_list();
                        (
                            v.uri().map(|u| u.to_string()).unwrap_or_default(),
                            v.title().map(|u| u.to_string()).unwrap_or_default(),
                            list.as_ref()
                                .map(|l| uris(l.back_list()))
                                .unwrap_or_default(),
                            list.as_ref()
                                .map(|l| uris(l.forward_list()))
                                .unwrap_or_default(),
                        )
                    }
                    None => {
                        let s = t.slept.clone().unwrap_or_default();
                        (s.url, s.title, Vec::new(), Vec::new())
                    }
                };
                let s = self.state_of(t);
                json!({
                    "id": t.id,
                    "awake": t.view.is_some(),
                    "asking": t.watch.as_ref().is_some_and(TabWatch::asking),
                    "front": t.id == self.front,
                    "last_shown_ms": t.last_shown_ms,
                    "url": url,
                    "title": title,
                    "back": back,
                    "forward": forward,
                    "playing": s.playing,
                    "capturing": s.capturing,
                    "uploading": s.uploading,
                    "typed": s.typed,
                    "asks": s.asks_before_close,
                    "memory_kb": t.watch.as_ref().and_then(TabWatch::memory_kb),
                    "note": t.note.map(Note::text),
                    "stopped": t.stopped,
                    "probe": t.probe,
                })
            })
            .collect();
        let state = json!({
            "seq": self.seq,
            "pid": std::process::id(),
            "now_ms": self.now_ms(),
            "ticks": self.ticks,
            "slept": self.slept,
            "front": self.front,
            "memory": {
                "total_kb": memory.total_kb,
                "available_kb": memory.available_kb,
                "pressure_some_avg10": memory.pressure_some_avg10,
            },
            "tabs": tabs,
        });
        let tmp = self.dir.join("state.json.tmp");
        if fs::write(&tmp, state.to_string()).is_ok() {
            let _ = fs::rename(&tmp, self.dir.join("state.json"));
        }
    }

    fn show_note(&self) {
        let text = self
            .tabs
            .iter()
            .find(|t| t.id == self.front)
            .and_then(|t| t.note)
            .map_or("", Note::text);
        self.note.set_text(text);
    }
}

/// A memory report from tab `id`: a notice in front or in use, a stop in the
/// back, as the core says.
fn memory_report(rig: &Shared, id: u32, kb: u64) {
    let stop = {
        let Ok(mut r) = rig.try_borrow_mut() else {
            return;
        };
        let Some(t) = r.tabs.iter().find(|t| t.id == id) else {
            return;
        };
        let use_ = memory_use(&r.state_of(t), Some(kb), sleep::WEB_PROCESS_LIMIT_KB);
        let Some(t) = r.tab(id) else { return };
        match use_ {
            MemoryUse::Stop if !t.stopped => {
                t.stopped = true;
                t.note = Some(Note::Stopped);
                t.view.clone()
            }
            MemoryUse::Notice => {
                if t.note.is_none() {
                    t.note = Some(Note::Heavy);
                }
                None
            }
            MemoryUse::Fine if t.note == Some(Note::Heavy) => {
                t.note = None;
                None
            }
            _ => None,
        }
    };
    if let Some(view) = stop {
        eprintln!("sleep-rig: tab {id} stopped at {kb} kB in the back");
        sleep::stop(&view);
    }
    let r = rig.borrow();
    r.show_note();
    r.write_state();
}

fn new_view(rig: &Shared, id: u32) -> (WebView, TabWatch) {
    let (view, mock) = {
        let r = rig.borrow();
        let view = WebView::builder()
            .web_context(&r.context)
            .network_session(&r.session)
            .build();
        (view, r.mock_capture)
    };
    if mock {
        if let Some(settings) = WebViewExt::settings(&view) {
            settings.set_enable_media_stream(true);
            settings.set_enable_mock_capture_devices(true);
        }
        view.connect_permission_request(|_, request| {
            if request.is::<UserMediaPermissionRequest>() {
                request.allow();
                return true;
            }
            false
        });
    }
    let weak = Rc::downgrade(rig);
    let watch = TabWatch::new(&view, move |kb| {
        if let Some(rig) = weak.upgrade() {
            memory_report(&rig, id, kb);
        }
    });
    view.set_vexpand(true);
    view.set_hexpand(true);
    (view, watch)
}

fn show_front(rig: &Shared, id: u32) {
    let mut r = rig.borrow_mut();
    let now = r.now_ms();
    let old = r.front;
    if old != id
        && let Some(t) = r.tab(old)
    {
        t.last_shown_ms = now;
    }
    r.front = id;
    if let Some(t) = r.tab(id) {
        t.last_shown_ms = now;
    }
    let view = r
        .tabs
        .iter()
        .find(|t| t.id == id)
        .and_then(|t| t.view.clone());
    if let Some(v) = view {
        r.stack.set_visible_child(&v);
        // Keys go to the front page, as in the browser.
        v.grab_focus();
    }
    r.show_note();
}

fn open(rig: &Shared, url: &str) {
    let id = {
        let mut r = rig.borrow_mut();
        r.next_id += 1;
        r.next_id
    };
    let (view, watch) = new_view(rig, id);
    {
        let mut r = rig.borrow_mut();
        r.stack.add_named(&view, Some(id.to_string().as_str()));
        let now = r.now_ms();
        r.tabs.push(Tab {
            id,
            view: Some(view.clone()),
            watch: Some(watch),
            slept: None,
            last_shown_ms: now,
            note: None,
            stopped: false,
            probe: String::new(),
        });
    }
    show_front(rig, id);
    view.load_uri(url);
}

/// Wakes a sleeping tab: a new view, its history back, its page loaded again
/// (never a form sent again).
fn wake(rig: &Shared, id: u32) {
    let slept = {
        let mut r = rig.borrow_mut();
        match r.tab(id) {
            Some(t) if t.view.is_none() => t.slept.take(),
            _ => return,
        }
    };
    let Some(slept) = slept else { return };
    let (view, watch) = new_view(rig, id);
    {
        let mut r = rig.borrow_mut();
        r.stack.add_named(&view, Some(id.to_string().as_str()));
        if let Some(t) = r.tab(id) {
            t.view = Some(view.clone());
            t.watch = Some(watch);
            t.note = Some(Note::Reloaded);
            t.stopped = false;
        }
    }
    let weak = Rc::downgrade(rig);
    sleep::restore(&view, &slept, move || {
        eprintln!("sleep-rig: tab {id} woke on a form's page; not sent again");
        let Some(rig) = weak.upgrade() else { return };
        let Ok(mut r) = rig.try_borrow_mut() else {
            return;
        };
        if let Some(t) = r.tab(id) {
            t.note = Some(Note::Resubmit);
        }
        r.show_note();
        r.write_state();
    });
    eprintln!("sleep-rig: tab {id} woke");
}

/// Puts a tab to sleep the way the browser does.
fn put_to_sleep(rig: &Shared, id: u32) {
    let (view, watch, end) = {
        let r = rig.borrow();
        let Some(t) = r.tabs.iter().find(|t| t.id == id) else {
            return;
        };
        let (Some(view), Some(watch)) = (t.view.clone(), t.watch.clone()) else {
            return;
        };
        if id == r.front {
            return;
        }
        (view, watch, !r.shares_process(id))
    };
    let in_back = {
        let weak = Rc::downgrade(rig);
        move || weak.upgrade().is_some_and(|r| r.borrow().front != id)
    };
    let weak = Rc::downgrade(rig);
    sleep::put_to_sleep(&view, &watch, end, in_back, move |outcome| {
        let Some(rig) = weak.upgrade() else { return };
        let mut r = rig.borrow_mut();
        let stack = r.stack.clone();
        let mut slept = false;
        if let (Outcome::Slept(saved), Some(t)) = (&outcome, r.tab(id))
            && let Some(v) = t.view.take()
        {
            t.watch = None;
            t.slept = Some(saved.clone());
            stack.remove(&v);
            t.note = None;
            slept = true;
        }
        if slept {
            r.slept += 1;
        }
        let how = if slept {
            if end { "slept" } else { "slept (process kept)" }
        } else {
            "stays"
        };
        eprintln!("sleep-rig: tab {id} {how}");
        r.write_state();
    });
    rig.borrow().write_state();
}

fn tick(rig: &Shared) {
    let ids = {
        let mut r = rig.borrow_mut();
        r.ticks += 1;
        let mem = read_memory(Path::new("/proc"));
        r.policy.next(&r.states(), &mem, r.now_ms())
    };
    for id in ids {
        put_to_sleep(rig, id.0);
    }
}

const PROBE: &str = r#"(() => {
  const a = document.querySelector("a");
  return document.body.innerText.trim() + " | " + (a ? a.textContent + " -> " + a.href : "no link");
})()"#;

fn probe(rig: &Shared, id: u32, view: &WebView) {
    let weak = Rc::downgrade(rig);
    view.evaluate_javascript(
        PROBE,
        Some("plutos-probe"),
        None,
        None::<&gio::Cancellable>,
        move |result| {
            let text = match result {
                Ok(v) => v.to_str().to_string(),
                Err(e) => format!("error: {e}"),
            };
            let Some(rig) = weak.upgrade() else { return };
            let mut r = rig.borrow_mut();
            if let Some(t) = r.tab(id) {
                t.probe = text;
            }
            r.write_state();
        },
    );
}

fn run(rig: &Shared, app: &gtk4::Application, line: &str) {
    let mut words = line.split_whitespace();
    let verb = words.next().unwrap_or("");
    let arg = words.next().unwrap_or("");
    let id: u32 = arg.parse().unwrap_or(0);
    let view_of = |id: u32| {
        rig.borrow()
            .tabs
            .iter()
            .find(|t| t.id == id)
            .and_then(|t| t.view.clone())
    };
    match verb {
        "open" => {
            open(rig, arg);
            tick(rig);
        }
        "go" => {
            if let Some(v) = view_of(id) {
                v.load_uri(words.next().unwrap_or(""));
            }
        }
        "back" => {
            if let Some(v) = view_of(id) {
                v.go_back();
            }
        }
        "reload" => {
            if let Some(v) = view_of(id) {
                let note = rig.borrow_mut().tab(id).and_then(|t| t.note.take());
                if note == Some(Note::Resubmit) {
                    sleep::send_again(&v);
                } else {
                    v.reload();
                }
            }
        }
        "front" => {
            wake(rig, id);
            show_front(rig, id);
            tick(rig);
        }
        "sleep" => put_to_sleep(rig, id),
        "end" => {
            if let Some(v) = view_of(id) {
                sleep::end_process(&v);
            }
        }
        "probe" => {
            if let Some(v) = view_of(id) {
                probe(rig, id, &v);
            }
        }
        "advance" => rig.borrow_mut().offset_ms += arg.parse::<u64>().unwrap_or(0),
        "tick" => tick(rig),
        "quit" => app.quit(),
        "" => return,
        other => eprintln!("sleep-rig: unknown command {other:?}"),
    }
    let mut r = rig.borrow_mut();
    r.seq += 1;
    r.write_state();
}

/// Reads command lines from the FIFO on a thread of its own.
fn read_commands(fifo: PathBuf, queue: Arc<Mutex<VecDeque<String>>>) {
    std::thread::spawn(move || {
        loop {
            // Blocks until the test opens the FIFO to write.
            let Ok(file) = fs::File::open(&fifo) else {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            for line in std::io::BufReader::new(file).lines() {
                let Ok(line) = line else { break };
                if let Ok(mut q) = queue.lock() {
                    q.push_back(line);
                }
            }
        }
    });
}

fn main() -> glib::ExitCode {
    // pikko-mem knows the browser by its process name.
    // SAFETY: PR_SET_NAME reads a NUL-terminated string of at most 16 bytes.
    unsafe {
        libc::prctl(libc::PR_SET_NAME, c"pikko-browser".as_ptr());
    }
    let dir = PathBuf::from(std::env::var_os("SLEEP_RIG_DIR").expect("SLEEP_RIG_DIR"));
    let extensions = std::env::var_os("SLEEP_RIG_EXTENSIONS")
        .map_or_else(|| PathBuf::from(sleep::EXTENSIONS_DIR), PathBuf::from);
    let mock_capture = std::env::var("SLEEP_RIG_MOCK_CAPTURE").is_ok_and(|v| v == "1");
    let tick_every = std::env::var("SLEEP_RIG_TICK_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .map_or(sleep::TICK, Duration::from_millis);

    let app = gtk4::Application::new(
        Some("org.pikkoos.Browser.SleepRig"),
        gio::ApplicationFlags::NON_UNIQUE,
    );
    app.connect_activate(move |app| {
        let window = gtk4::ApplicationWindow::new(app);
        window.set_title(Some("Sleep rig"));
        window.set_default_size(1200, 800);
        let column = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let note = gtk4::Label::new(None);
        let stack = gtk4::Stack::new();
        stack.set_vexpand(true);
        column.append(&note);
        column.append(&stack);
        window.set_child(Some(&column));
        window.present();

        let rig: Shared = Rc::new(RefCell::new(Rig {
            dir: dir.clone(),
            tabs: Vec::new(),
            front: 0,
            next_id: 0,
            start: Instant::now(),
            offset_ms: 0,
            seq: 0,
            ticks: 0,
            slept: 0,
            mock_capture,
            stack,
            note,
            context: sleep::page_context(&extensions),
            session: NetworkSession::new_ephemeral(),
            policy: SleepPolicy::default(),
        }));
        rig.borrow().write_state();

        let queue = Arc::new(Mutex::new(VecDeque::new()));
        read_commands(dir.join("cmd"), Arc::clone(&queue));
        {
            let rig = Rc::clone(&rig);
            let app = app.clone();
            glib::timeout_add_local(Duration::from_millis(50), move || {
                let lines: Vec<String> = queue
                    .lock()
                    .map(|mut q| q.drain(..).collect())
                    .unwrap_or_default();
                for line in lines {
                    run(&rig, &app, &line);
                }
                glib::ControlFlow::Continue
            });
        }
        {
            let rig = Rc::clone(&rig);
            glib::timeout_add_local(tick_every, move || {
                tick(&rig);
                glib::ControlFlow::Continue
            });
        }
        {
            let rig = Rc::clone(&rig);
            glib::timeout_add_local(Duration::from_millis(500), move || {
                if let Ok(r) = rig.try_borrow() {
                    r.write_state();
                }
                glib::ControlFlow::Continue
            });
        }
    });
    app.run_with_args::<&str>(&[])
}
