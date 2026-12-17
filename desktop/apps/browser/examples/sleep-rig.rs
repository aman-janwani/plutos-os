//! The sleep rig (test only, never packaged): a window of tabs that sleep,
//! for `desktop/docker/cc-tests/t_browser_mem.sh`, until the browser's own
//! tabs (Task 45c) take `pikko_browser::sleep` in.
//!
//! Its tabs are real WebKit views in the browser's page context
//! (`sleep::page_context`, with its memory limit), and the core's
//! `SleepPolicy` decides which sleep, as in the browser. It names its process
//! `pikko-browser`, so `pikko-mem` counts it as the Browser group.
//!
//! `SLEEP_RIG_DIR` holds `cmd` (a FIFO the test writes lines to) and
//! `state.json` (written after every change). Commands:
//! - `open URL`: a new tab at the front;
//! - `go ID URL`: load URL in an awake tab;
//! - `back ID`: go back in an awake tab;
//! - `front ID`: bring a tab to the front, waking it when it sleeps;
//! - `sleep ID`: put a tab to sleep as the policy does (asking it first);
//! - `advance MS`: move the rig's clock on (for the 10-minute rule);
//! - `tick`: run the policy now;
//! - `quit`.
//!
//! `SLEEP_RIG_TICK_MS` changes how often the policy runs (default
//! `sleep::TICK`).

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
use pikko_browser::sleep::{self, Answer, Note, SleptTab};
use pikko_browser_core::{SleepPolicy, TabId, TabState, read_memory};
use serde_json::json;
use webkit6::prelude::*;
use webkit6::{BackForwardListItem, LoadEvent, NetworkSession, WebContext, WebView};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Normal,
    StoppedLoading,
    Stopped,
}

struct Tab {
    id: u32,
    view: Option<WebView>,
    slept: Option<SleptTab>,
    last_shown_ms: u64,
    asks: bool,
    asking: bool,
    note: Option<Note>,
    stopped: bool,
    page: Page,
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

    fn states(&self) -> Vec<TabState> {
        let now = self.now_ms();
        self.tabs
            .iter()
            .map(|t| TabState {
                id: TabId(t.id),
                // A tab being asked counts as going to sleep, so the policy
                // doesn't pick another in its place meanwhile.
                awake: t.view.is_some() && !t.asking,
                front: t.id == self.front,
                last_shown_ms: if t.id == self.front {
                    now
                } else {
                    t.last_shown_ms
                },
                playing: t.view.as_ref().is_some_and(|v| v.is_playing_audio()),
                assistant: false,
                asks_before_close: t.asks,
            })
            .collect()
    }

    fn write_state(&self) {
        let memory = read_memory(Path::new("/proc"));
        let tabs: Vec<_> = self
            .tabs
            .iter()
            .map(|t| {
                let (url, title, back, forward, playing) = match &t.view {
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
                            v.is_playing_audio(),
                        )
                    }
                    None => {
                        let s = t.slept.clone().unwrap_or_default();
                        (s.url, s.title, Vec::new(), Vec::new(), false)
                    }
                };
                let reload = if t.page == Page::Stopped {
                    url.clone()
                } else {
                    String::new()
                };
                let page = match t.page {
                    Page::Normal => "normal",
                    Page::StoppedLoading => "stopping",
                    Page::Stopped => "stopped",
                };
                json!({
                    "id": t.id,
                    "awake": t.view.is_some(),
                    "asking": t.asking,
                    "front": t.id == self.front,
                    "last_shown_ms": t.last_shown_ms,
                    "url": url,
                    "title": title,
                    "back": back,
                    "forward": forward,
                    "playing": playing,
                    "asks": t.asks,
                    "note": t.note.map(Note::text),
                    "stopped": t.stopped,
                    "page": page,
                    "reload": reload,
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

fn new_view(rig: &Shared, id: u32) -> WebView {
    let view = {
        let r = rig.borrow();
        WebView::builder()
            .web_context(&r.context)
            .network_session(&r.session)
            .build()
    };
    let weak = Rc::downgrade(rig);
    // Marked at once, before the stopped page's own load events arrive.
    sleep::on_stopped(&view, move |_| {
        eprintln!("sleep-rig: tab {id} stopped at the memory limit");
        let Some(rig) = weak.upgrade() else { return };
        let Ok(mut r) = rig.try_borrow_mut() else {
            eprintln!("sleep-rig: tab {id}: the rig was busy");
            return;
        };
        if let Some(t) = r.tab(id) {
            t.stopped = true;
            t.note = Some(Note::Stopped);
            t.page = Page::StoppedLoading;
        }
        r.show_note();
        r.write_state();
    });
    let weak = Rc::downgrade(rig);
    view.connect_load_changed(move |_, event| {
        let Some(rig) = weak.upgrade() else { return };
        let Ok(mut r) = rig.try_borrow_mut() else {
            return;
        };
        let Some(t) = r.tab(id) else { return };
        match (t.page, event) {
            (Page::StoppedLoading, LoadEvent::Finished) => t.page = Page::Stopped,
            (Page::Stopped, LoadEvent::Started) => {
                // Reload: the page again, without the note.
                t.page = Page::Normal;
                t.note = None;
            }
            (_, LoadEvent::Committed) => t.asks = false,
            _ => {}
        }
    });
    view.set_vexpand(true);
    view.set_hexpand(true);
    view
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
    let view = new_view(rig, id);
    {
        let mut r = rig.borrow_mut();
        r.stack.add_named(&view, Some(id.to_string().as_str()));
        let now = r.now_ms();
        r.tabs.push(Tab {
            id,
            view: Some(view.clone()),
            slept: None,
            last_shown_ms: now,
            asks: false,
            asking: false,
            note: None,
            stopped: false,
            page: Page::Normal,
        });
    }
    show_front(rig, id);
    view.load_uri(url);
}

/// Wakes a sleeping tab: a new view, its history back, its page loaded again.
fn wake(rig: &Shared, id: u32) {
    let slept = {
        let mut r = rig.borrow_mut();
        match r.tab(id) {
            Some(t) if t.view.is_none() => t.slept.take(),
            _ => return,
        }
    };
    let Some(slept) = slept else { return };
    let view = new_view(rig, id);
    {
        let mut r = rig.borrow_mut();
        r.stack.add_named(&view, Some(id.to_string().as_str()));
        if let Some(t) = r.tab(id) {
            t.view = Some(view.clone());
            t.note = Some(Note::Reloaded);
            t.page = Page::Normal;
        }
    }
    sleep::restore(&view, &slept);
    eprintln!("sleep-rig: tab {id} woke");
}

/// Puts a tab to sleep the way the browser does: ask it, then keep its
/// history and close its view.
fn put_to_sleep(rig: &Shared, id: u32) {
    let view = {
        let mut r = rig.borrow_mut();
        let front = r.front;
        match r.tab(id) {
            Some(t) if t.id != front && !t.asking => {
                t.asking = t.view.is_some();
                t.view.clone()
            }
            _ => None,
        }
    };
    let Some(view) = view else { return };
    let weak = Rc::downgrade(rig);
    sleep::ask_to_close(&view, move |answer| {
        let Some(rig) = weak.upgrade() else { return };
        let mut r = rig.borrow_mut();
        let front = r.front;
        let stack = r.stack.clone();
        let mut slept = false;
        if let Some(t) = r.tab(id) {
            t.asking = false;
            match answer {
                // It came to the front meanwhile: it stays.
                Answer::Closes if t.id == front => {}
                Answer::Closes => {
                    if let Some(v) = t.view.take() {
                        t.slept = Some(sleep::save(&v));
                        // No tab here opens another, so none shares a process.
                        sleep::end_process(&v);
                        stack.remove(&v);
                        t.note = None;
                        slept = true;
                    }
                }
                Answer::AsksBeforeClose => t.asks = true,
                Answer::NoAnswer => {}
            }
        }
        if slept {
            r.slept += 1;
        }
        eprintln!("sleep-rig: tab {id} answered {answer:?}");
        r.write_state();
    });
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
        "front" => {
            wake(rig, id);
            show_front(rig, id);
            tick(rig);
        }
        "sleep" => put_to_sleep(rig, id),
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
            stack,
            note,
            context: sleep::page_context(),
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
