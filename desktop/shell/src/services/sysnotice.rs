//! Crash and out-of-memory notices, from the journal.
//!
//! [`Watcher::start`] follows the signed-in user's own journal with
//! `journalctl` (a fixed argv, no shell; `--user` reads exactly that user's
//! journal, which is all a user outside `adm` may read, and where their
//! coredump lines land, ruling 25). A second follower without `--user`, for
//! systemd-oomd's own line, runs only if the user can read the system
//! journal; when they can't, one log line says so and only the user-journal
//! source runs (rulings 14, 25).
//!
//! Each line is parsed by [`pikko_syscore::crash::parse_journal_line`]; a
//! line over [`MAX_LINE`] bytes is ignored. A crash of a reportable app (not
//! the shell, the compositor, agentd or WebKit helpers) posts "{App} closed
//! unexpectedly" with **Reopen** (only for a desktop id [`apps::launch`]
//! accepts) and **Send a report**; the same app crashing again within 60
//! seconds updates that notice ("{App} keeps closing (5 times)"). An oomd
//! kill posts [`oom_copy`] with **Reopen** when the app is known.
//!
//! **Send a report** opens the link [`report_url`] builds (scrubbed: no home
//! paths, user or host name) in the default `https` handler, and only then;
//! nothing is sent anywhere by the shell itself. A web page asks for it with
//! `Call::CrashReport { id }` and never supplies or sees the URL.
//!
//! A follower whose `journalctl` ends is started once more; if that ends too
//! it logs and stops (no busy loop). Test hook: `PIKKO_JOURNALCTL` names the
//! program instead of `journalctl` (the rig's fixture shim, test-hooks only).
//!
//! Everything but the reader threads runs on the main loop.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, Read};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::{gio, glib};
use pikko_shell_core::notify::Incoming;
use pikko_syscore::crash::{
    COREDUMP_MESSAGE_ID, Coalesced, Coalescer, Crash, OomKill, ScrubCtx, SystemEvent,
    app_from_unit, display_name, is_reportable, parse_journal_line, report_url,
};
use pikko_syscore::lowres::oom_copy;

use super::apps;
use super::notifications::Server;

/// The longest journal line read; a longer one is dropped whole.
pub const MAX_LINE: usize = 64 * 1024;
/// Waits before the one restart of a follower that ended.
const RESTART_AFTER: Duration = Duration::from_secs(2);
/// How many crash notices keep their crash for **Send a report**.
const KEPT: usize = 32;

const APP_NAME: &str = "Plutos";
const REOPEN: (&str, &str) = ("reopen", "Reopen");
const REPORT: (&str, &str) = ("report", "Send a report");
const UNNAMED: &str = "An app";

fn journalctl() -> String {
    #[cfg(feature = "test-hooks")]
    if let Ok(p) = std::env::var("PIKKO_JOURNALCTL")
        && !p.is_empty()
    {
        return p;
    }
    "journalctl".to_owned()
}

/// The user journal's coredump lines and the user manager's `systemd`
/// lines (where oomd's kill is told, picked out by `parse_journal_line`).
fn user_argv() -> Vec<String> {
    [
        "--user",
        "--follow",
        "--output=json",
        "--no-pager",
        "--lines=0",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .chain([
        format!("MESSAGE_ID={COREDUMP_MESSAGE_ID}"),
        "+".to_owned(),
        "SYSLOG_IDENTIFIER=systemd".to_owned(),
    ])
    .collect()
}

/// systemd-oomd's own line, in the system journal.
fn oomd_argv() -> Vec<String> {
    [
        "--follow",
        "--output=json",
        "--no-pager",
        "--lines=0",
        "SYSLOG_IDENTIFIER=systemd-oomd",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect()
}

/// Whether the user can read the system journal.
fn system_journal_readable() -> bool {
    Command::new(journalctl())
        .args(["-n0", "--no-pager"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Spawns `journalctl` with `argv`, going with the shell if it dies.
fn spawn(argv: &[String]) -> std::io::Result<std::process::Child> {
    let mut cmd = Command::new(journalctl());
    cmd.args(argv)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // SAFETY: runs in the child between fork and exec; prctl is
    // async-signal-safe and touches nothing of the parent's.
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    cmd.spawn()
}

/// Reads lines of at most [`MAX_LINE`] bytes from `r` into `f`; a longer
/// line is skipped to its end and never kept. Returns when `r` ends, or
/// when `f` returns false.
fn read_lines(r: impl Read, mut f: impl FnMut(Vec<u8>) -> bool) {
    let mut r = std::io::BufReader::new(r);
    let mut skipping = false;
    loop {
        let mut buf = Vec::new();
        let n = match r
            .by_ref()
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut buf)
        {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        let complete = buf.last() == Some(&b'\n');
        if complete {
            buf.pop();
        }
        if skipping || (!complete && n > MAX_LINE) {
            // The rest of an oversize line is dropped too.
            skipping = !complete;
            continue;
        }
        if !complete {
            // End of input in the middle of a line: nothing to parse.
            return;
        }
        if !f(buf) {
            return;
        }
    }
}

/// One follower on its own thread: runs `argv`, sends every line, and once
/// the child ends starts it one more time before giving up.
fn follow(name: &'static str, argv: Vec<String>, tx: async_channel::Sender<Vec<u8>>) {
    let spawned = std::thread::Builder::new()
        .name(format!("pikko-journal-{name}"))
        .spawn(move || {
            for attempt in 0..2 {
                match spawn(&argv) {
                    Ok(mut child) => {
                        let mut open = true;
                        if let Some(out) = child.stdout.take() {
                            read_lines(out, |line| {
                                open = tx.send_blocking(line).is_ok();
                                open
                            });
                        }
                        let _ = child.kill();
                        let _ = child.wait();
                        if !open {
                            // The shell side is gone.
                            return;
                        }
                    }
                    Err(e) => eprintln!("pikko-shell: {name} journal: {e}"),
                }
                if attempt == 0 {
                    std::thread::sleep(RESTART_AFTER);
                }
            }
            eprintln!("pikko-shell: the {name} journal follower ended; crash notices from it stop");
        });
    if let Err(e) = spawned {
        eprintln!("pikko-shell: the {name} journal follower didn't start: {e}");
    }
}

/// The name of `desktop_id` (with or without `.desktop`) if the app is one
/// the shell would launch.
fn desktop_name(id: &str) -> Option<String> {
    let want = format!("{id}.desktop");
    apps::list()
        .into_iter()
        .find(|(d, _)| *d == want || d == id)
        .map(|(_, n)| n)
}

/// Undoes systemd's `\xNN` escapes in a unit name's id.
fn unescape(id: &str) -> Option<String> {
    let b = id.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' {
            let hex = id.get(i + 2..i + 4)?;
            if b.get(i + 1) != Some(&b'x') {
                return None;
            }
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// A Pikko app's unit as `app-pikko-<id>-<rand>.scope`, the shape
/// [`app_from_unit`] reads: the app runs as `app-pikko-<id>@<rand>.service`
/// (or, started by an older shell, `app-pikko-<id>-<rand>.service`) or in
/// a scope; any of them ends up here. `<id>` has no raw `@` (it is written
/// `\x40`), so the last `@` is the separator.
fn scope_name(unit: &str) -> String {
    match unit.strip_suffix(".service") {
        Some(base) => match base.rsplit_once('@') {
            Some((id, rand)) => format!("{id}-{rand}.scope"),
            None => format!("{base}.scope"),
        },
        None => unit.to_owned(),
    }
}

/// The app's name and, when it may be reopened, its desktop id (with
/// `.desktop`), for a crash.
fn name_crash(c: &Crash) -> Option<(String, Option<String>)> {
    let mut c = c.clone();
    c.user_unit = c.user_unit.as_deref().map(scope_name);
    display_name(&c, |id| desktop_name(&unescape(id)?)).map(|(name, id)| {
        let id = id
            .and_then(|i| unescape(&i))
            .map(|i| format!("{i}.desktop"));
        (name, id)
    })
}

/// The name and desktop id of the app systemd-oomd killed, by its unit.
fn name_oom(k: &OomKill) -> Option<(String, String)> {
    let id = unescape(&app_from_unit(&scope_name(&k.unit))?)?;
    let name = desktop_name(&id)?;
    Some((name, format!("{id}.desktop")))
}

fn os_version() -> String {
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|t| {
            t.lines()
                .find_map(|l| l.strip_prefix("PRETTY_NAME="))
                .map(|v| v.trim().trim_matches('"').to_owned())
        })
        .unwrap_or_default()
}

fn scrub_ctx() -> ScrubCtx {
    ScrubCtx {
        home: glib::home_dir().to_string_lossy().into_owned(),
        user: glib::user_name().to_string_lossy().into_owned(),
        host: glib::host_name().to_string(),
    }
}

/// Opens the scrubbed report link for `crash` in the default `https`
/// handler.
fn open_report(crash: &Crash, app: &str) {
    let url = report_url(
        crash,
        app,
        env!("CARGO_PKG_VERSION"),
        &os_version(),
        &scrub_ctx(),
    );
    glib::MainContext::default().spawn_local(async move {
        if let Err(e) =
            gio::AppInfo::launch_default_for_uri_future(&url, None::<&gio::AppLaunchContext>).await
        {
            eprintln!("pikko-shell: the report link didn't open: {e}");
        }
    });
}

fn reopen(desktop_id: String) {
    glib::MainContext::default().spawn_local(async move {
        if let Err(e) = apps::launch(&desktop_id).await {
            eprintln!("pikko-shell: reopen didn't start the app: {e:?}");
        }
    });
}

#[derive(Default)]
struct Inner {
    coalescer: Coalescer,
    /// The open notice for an app name (to update on a repeat).
    last: HashMap<String, u32>,
    /// What **Send a report** needs, by notification id (the newest
    /// [`KEPT`]).
    reports: Vec<(u32, Crash, String)>,
}

pub struct Watcher {
    notifications: Rc<Server>,
    inner: RefCell<Inner>,
}

impl Watcher {
    /// Starts following the journal. Keep the result as long as the shell
    /// runs.
    pub fn start(notifications: Rc<Server>) -> Rc<Watcher> {
        let w = Rc::new(Watcher {
            notifications,
            inner: RefCell::new(Inner::default()),
        });
        let (tx, rx) = async_channel::bounded::<Vec<u8>>(64);
        follow("user", user_argv(), tx.clone());
        // Off the main loop: `journalctl -n0` can take a moment.
        let oomd_tx = tx;
        let _ = std::thread::Builder::new()
            .name("pikko-journal-probe".to_owned())
            .spawn(move || {
                if system_journal_readable() {
                    follow("system", oomd_argv(), oomd_tx);
                } else {
                    eprintln!(
                        "pikko-shell: the system journal isn't readable; only the user journal is watched for crash notices"
                    );
                }
            });
        let weak = Rc::downgrade(&w);
        glib::MainContext::default().spawn_local(async move {
            while let Ok(line) = rx.recv().await {
                let Some(w) = weak.upgrade() else { return };
                if let Ok(line) = String::from_utf8(line)
                    && let Some(event) = parse_journal_line(&line)
                {
                    w.handle(event, Instant::now());
                }
            }
        });
        w
    }

    fn handle(self: &Rc<Self>, event: SystemEvent, now: Instant) {
        match event {
            SystemEvent::Crash(c) => self.crashed(c, now),
            SystemEvent::OomKill(k) => self.oom_killed(&k),
        }
    }

    fn crashed(self: &Rc<Self>, c: Crash, now: Instant) {
        if !is_reportable(&c) {
            return;
        }
        let named = name_crash(&c);
        let (name, desktop_id) = match &named {
            Some((n, id)) => (Some(n.clone()), id.clone()),
            None => (None, None),
        };
        let shown = name.clone().unwrap_or_else(|| UNNAMED.to_owned());
        let key = name.clone().unwrap_or_default();
        let (counted, replaces_id) = {
            let mut inner = self.inner.borrow_mut();
            let counted = inner.coalescer.record(&key, now);
            let replaces = match counted {
                Coalesced::Repeat { .. } => inner.last.get(&key).copied().unwrap_or(0),
                Coalesced::First => 0,
            };
            (counted, replaces)
        };
        let summary = match counted {
            Coalesced::First => format!("{shown} closed unexpectedly"),
            Coalesced::Repeat { count } => format!("{shown} keeps closing ({count} times)"),
        };
        let mut actions = Vec::new();
        if desktop_id.is_some() {
            actions.push((REOPEN.0.to_owned(), REOPEN.1.to_owned()));
        }
        actions.push((REPORT.0.to_owned(), REPORT.1.to_owned()));
        let incoming = Incoming {
            app_name: APP_NAME.to_owned(),
            summary,
            body: String::new(),
            actions,
            expire_timeout: -1,
            replaces_id,
            desktop_entry: None,
            critical: false,
        };
        let crash = c.clone();
        let report_name = shown.clone();
        let id = self
            .notifications
            .notify_own(incoming, move |action| match action {
                a if a == REOPEN.0 => {
                    if let Some(d) = &desktop_id {
                        reopen(d.clone());
                    }
                }
                a if a == REPORT.0 => open_report(&crash, &report_name),
                _ => {}
            });
        let mut inner = self.inner.borrow_mut();
        inner.last.insert(key, id);
        inner.reports.retain(|(i, _, _)| *i != id);
        inner.reports.push((id, c, shown));
        if inner.reports.len() > KEPT {
            inner.reports.remove(0);
        }
    }

    fn oom_killed(self: &Rc<Self>, k: &OomKill) {
        let named = name_oom(k);
        let shown = named.as_ref().map_or(UNNAMED, |(n, _)| n.as_str());
        let mut actions = Vec::new();
        if named.is_some() {
            actions.push((REOPEN.0.to_owned(), REOPEN.1.to_owned()));
        }
        let incoming = Incoming {
            app_name: APP_NAME.to_owned(),
            summary: oom_copy(shown),
            body: String::new(),
            actions,
            expire_timeout: -1,
            replaces_id: 0,
            desktop_entry: None,
            critical: false,
        };
        let desktop_id = named.map(|(_, id)| id);
        self.notifications.notify_own(incoming, move |action| {
            if action == REOPEN.0
                && let Some(d) = &desktop_id
            {
                reopen(d.clone());
            }
        });
    }

    /// `Call::CrashReport { id }`: opens the report link for the crash
    /// notice `id`. False if `id` isn't a crash notice kept here.
    pub fn report(&self, id: u32) -> bool {
        let found = self
            .inner
            .borrow()
            .reports
            .iter()
            .find(|(i, _, _)| *i == id)
            .map(|(_, c, n)| (c.clone(), n.clone()));
        match found {
            Some((c, n)) => {
                open_report(&c, &n);
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_unit_names_its_app_whichever_form_it_has() {
        for unit in [
            "app-pikko-org.gimp.GIMP@0a1b2c3d.service",
            "app-pikko-org.gimp.GIMP-0a1b2c3d.service",
            "app-pikko-org.gimp.GIMP-01234567.scope",
        ] {
            assert_eq!(
                app_from_unit(&scope_name(unit)).as_deref(),
                Some("org.gimp.GIMP"),
                "{unit}"
            );
        }
        assert_eq!(
            app_from_unit(&scope_name("app-pikko-my\\x2dapp@00000001.service")).as_deref(),
            Some("my\\x2dapp")
        );
        assert_eq!(app_from_unit(&scope_name("pikko-shell.service")), None);
    }
}
