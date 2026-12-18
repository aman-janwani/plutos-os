//! Tabs that sleep, and pages that use too much memory (design section 5).
//!
//! The decisions are `pikko_browser_core::sleep` (`SleepPolicy`,
//! `memory_use`); this file does them to a WebKit view:
//! - [`TabWatch`] watches one view for what keeps it awake: text entered (or
//!   a value the assistant set) since its page loaded, media playing even muted, a
//!   camera, microphone or screen in use, an upload, a page that asked before
//!   closing, and how much memory its web process uses (reported by our web
//!   process extension, `pikko-browser-pages`). [`TabWatch::state`] gives the
//!   policy its `TabState`.
//! - [`put_to_sleep`] asks the page first (`try_close`; a page that asks
//!   before closing answers no and stays awake), keeps its history, frees its
//!   process unless a popup or its opener shares it, and never puts a tab to
//!   sleep that came to the front meanwhile.
//! - [`restore`] brings the history back into a new view and reloads its page
//!   ([`Note::Reloaded`]). A page that came from a form is never sent again:
//!   [`Note::Resubmit`] asks, and only Reload sends it.
//! - [`page_context`] gives each web process a memory limit; WebKit never
//!   kills a page for it. The browser stops a page over the limit only in the
//!   back, after a grace ([`stop`], [`Note::Stopped`]); the tab the person
//!   sees gets [`Note::Heavy`] instead. Without the extension, WebKit's own
//!   kill at [`FALLBACK_KILL_THRESHOLD`] times the limit takes over, and the
//!   browser says so.
//!
//! Task 45c's tab list calls these: a `TabWatch` per view, the policy every
//! [`TICK`] and on every tab change, `memory_use` on every memory report, and
//! its own `close` handler leaves a view alone while [`is_asking`]. Its crash
//! handler acts only on [`crashed`] (never on our own endings).

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use gtk4::glib::{self, SignalHandlerId, SourceId};
use pikko_browser_core::{TabId, TabState};
use webkit6::prelude::*;
use webkit6::{
    LoadEvent, MediaCaptureState, MemoryPressureSettings, NavigationPolicyDecision, NavigationType,
    PolicyDecisionType, ScriptDialogType, UserContentInjectedFrames, UserScript,
    UserScriptInjectionTime, WebContext, WebProcessTerminationReason, WebView, WebViewSessionState,
};

/// How often the browser looks at its tabs and at memory (and at once when a
/// tab opens or comes to the front).
pub const TICK: Duration = Duration::from_secs(15);

/// The most memory one web process may use, in MB. Task 45k may change it.
pub const WEB_PROCESS_LIMIT_MB: u32 = 1024;
/// The same, in kB, for `pikko_browser_core::sleep::memory_use`.
pub const WEB_PROCESS_LIMIT_KB: u64 = WEB_PROCESS_LIMIT_MB as u64 * 1024;

/// The share of the limit at which WebKit starts freeing caches (its own
/// default is 0.33): near the limit only, so a heavy page that is fine is
/// not purged over and over.
pub const CONSERVATIVE_THRESHOLD: f64 = 0.8;
/// The share at which it frees harder (its own default is 0.5).
pub const STRICT_THRESHOLD: f64 = 0.9;

/// How often each web process measures itself for WebKit's own thresholds,
/// in seconds (WebKit's default is 30).
pub const POLL_INTERVAL_S: f64 = 5.0;

/// Without the extension's reports, WebKit kills a page at this share of the
/// limit, in front or not, rather than nothing stopping a runaway at all.
pub const FALLBACK_KILL_THRESHOLD: f64 = 1.5;

/// Where 45l installs `pikko-browser-pages` (WebKit loads every library in
/// the folder; 45l makes it root-owned with only this library in it).
pub const EXTENSIONS_DIR: &str = "/usr/lib/pikko-browser/web-process-extensions";
/// The extension's file in that folder.
pub const EXTENSION_FILE: &str = "libpikko_browser_pages.so";
/// The user message the extension sends: the web process's PSS in kB.
pub const MEMORY_MESSAGE: &str = "pikko-memory-kb";

/// How long a page has to answer [`ask_to_close`]. A page that is stuck
/// stays awake this time.
pub const ANSWER_WAIT: Duration = Duration::from_secs(3);

/// The script world of the watch (never the page's own world).
pub const WORLD: &str = "plutos-sleep";
const WATCH_HANDLER: &str = "pikkoSleepWatch";
// Every frame says whether its own media plays, muted or not, and once per
// page that text was entered: a trusted input event on a text field or
// editable content (typing, an input method, dictation, paste). Keys that
// only move or act (space to scroll, arrows, j and k) are not text. Media
// that WebKit paused only because the tab went to the back (it pauses muted
// video there) still counts until the tab is shown again. It reads nothing
// else of the page, and never what was typed.
const WATCH_SCRIPT: &str = r#"(() => {
  const frame = Math.random().toString(36).slice(2);
  const post = (m) => {
    try {
      window.webkit.messageHandlers.pikkoSleepWatch.postMessage(JSON.stringify(Object.assign({ frame }, m)));
    } catch (e) {}
  };
  const pausedHidden = new WeakSet();
  let was = null;
  const say = (now) => {
    if (now === was) return;
    was = now;
    post({ playing: now });
  };
  const look = () => say([...document.querySelectorAll("video, audio")].some((m) => (!m.paused && !m.ended) || pausedHidden.has(m)));
  const seen = (e) => {
    if (e.type === "pause" && document.hidden) pausedHidden.add(e.target);
    else pausedHidden.delete(e.target);
    look();
  };
  for (const e of ["playing", "play", "pause", "ended", "emptied", "abort"]) document.addEventListener(e, seen, true);
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) return;
    for (const m of document.querySelectorAll("video, audio")) pausedHidden.delete(m);
    look();
  });
  addEventListener("pagehide", () => say(false));
  const text = /^(text|search|email|url|tel|password|number)$/;
  let typed = false;
  document.addEventListener("input", (e) => {
    const t = e.target;
    const editable = t && (t.isContentEditable || t.tagName === "TEXTAREA" || (t.tagName === "INPUT" && text.test(t.type)));
    if (typed || !e.isTrusted || !editable) return;
    typed = true;
    post({ typed: true });
  }, true);
})();"#;

/// The note on a tab that was woken: its page was loaded again.
pub const RELOADED: &str = "Reloaded to save memory";
/// What a stopped page says.
pub const STOPPED: &str = "This page used too much memory, so it was stopped.";
/// The button on a stopped page.
pub const RELOAD: &str = "Reload";
/// The notice on the tab the person sees when it is over the limit.
pub const HEAVY: &str = "This page is using a lot of memory";
/// The bar on a woken page that came from a form.
pub const RESUBMIT: &str = "Reload to send the form again?";

/// A note the chrome shows on a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    /// The tab slept and its page was loaded again.
    Reloaded,
    /// Its page went over the limit in the back and was stopped.
    Stopped,
    /// It is over the limit, and the person sees it or uses it.
    Heavy,
    /// It woke on a page that came from a form, which was not sent again.
    Resubmit,
}

impl Note {
    pub fn text(self) -> &'static str {
        match self {
            Note::Reloaded => RELOADED,
            Note::Stopped => STOPPED,
            Note::Heavy => HEAVY,
            Note::Resubmit => RESUBMIT,
        }
    }
}

/// The memory limit of every web process of the page context. With the
/// extension (`extension`), WebKit never kills a page for it (kill threshold
/// 0): the browser stops only background pages, from the extension's reports.
/// Without it, WebKit kills any page at [`FALLBACK_KILL_THRESHOLD`] times the
/// limit.
pub fn memory_pressure_settings(extension: bool) -> MemoryPressureSettings {
    let mut s = MemoryPressureSettings::new();
    s.set_memory_limit(WEB_PROCESS_LIMIT_MB);
    // Each threshold must stay between its neighbours as it is set: the kill
    // first, then strict, then conservative.
    let kill = if extension {
        0.0
    } else {
        FALLBACK_KILL_THRESHOLD
    };
    s.set_kill_threshold(kill);
    s.set_strict_threshold(STRICT_THRESHOLD);
    s.set_conservative_threshold(CONSERVATIVE_THRESHOLD);
    s.set_poll_interval(POLL_INTERVAL_S);
    s
}

/// Our web process extension is in `extensions`.
pub fn has_extension(extensions: &Path) -> bool {
    extensions.join(EXTENSION_FILE).is_file()
}

/// The pages' web context: [`memory_pressure_settings`], and our web process
/// extension from `extensions` (normally [`EXTENSIONS_DIR`]). Both can only be
/// given before the first page, so Task 45b's `PageViews::new` makes its
/// context here, once. When the extension is missing it says so, and WebKit's
/// own kill takes over.
pub fn page_context(extensions: &Path) -> WebContext {
    let extension = has_extension(extensions);
    if !extension {
        eprintln!(
            "Plutos Browser: the memory watch is missing ({}); WebKit will stop any page over {} MB \
             instead, even the one in front.",
            extensions.join(EXTENSION_FILE).display(),
            (f64::from(WEB_PROCESS_LIMIT_MB) * FALLBACK_KILL_THRESHOLD) as u32
        );
    }
    let context = WebContext::builder()
        .memory_pressure_settings(&memory_pressure_settings(extension))
        .build();
    if let Some(dir) = extensions.to_str() {
        context.set_web_process_extensions_directory(dir);
    }
    context
}

/// Whether a web process ended by crashing. Our own endings (sleep, [`stop`]:
/// TerminatedByApi) are not crashes.
pub fn crashed(reason: WebProcessTerminationReason) -> bool {
    reason == WebProcessTerminationReason::Crashed
}

#[derive(Default)]
struct Seen {
    asking: bool,
    asks_before_close: bool,
    typed: bool,
    uploads: u32,
    media: HashSet<String>,
    memory_kb: Option<u64>,
}

impl Seen {
    fn new_page(&mut self) {
        self.asks_before_close = false;
        self.typed = false;
        self.uploads = 0;
        self.media.clear();
    }
}

/// Watches one tab's view for what keeps it awake and for its memory.
#[derive(Clone)]
pub struct TabWatch {
    seen: Rc<RefCell<Seen>>,
    view: glib::WeakRef<WebView>,
}

impl TabWatch {
    /// Starts watching `view`. `on_memory` runs with each memory report (kB).
    pub fn new(view: &WebView, on_memory: impl Fn(u64) + 'static) -> TabWatch {
        let seen = Rc::new(RefCell::new(Seen::default()));


        {
            let seen = Rc::clone(&seen);
            view.connect_load_changed(move |_, event| {
                if event == LoadEvent::Committed {
                    seen.borrow_mut().new_page();
                }
            });
        }
        {
            let seen = Rc::clone(&seen);
            view.connect_resource_load_started(move |_, resource, request| {
                let method = request.http_method().map(|m| m.to_ascii_uppercase());
                if !matches!(method.as_deref(), Some("POST" | "PUT" | "PATCH")) {
                    return;
                }
                seen.borrow_mut().uploads += 1;
                let seen = Rc::clone(&seen);
                let counted = Cell::new(true);
                // `finished` comes after `failed` too.
                resource.connect_finished(move |_| {
                    if counted.replace(false) {
                        let mut s = seen.borrow_mut();
                        s.uploads = s.uploads.saturating_sub(1);
                    }
                });
            });
        }
        {
            let seen = Rc::clone(&seen);
            view.connect_user_message_received(move |_, message| {
                if message.name().as_deref() != Some(MEMORY_MESSAGE) {
                    return false;
                }
                if let Some(kb) = message.parameters().and_then(|v| v.get::<u64>()) {
                    seen.borrow_mut().memory_kb = Some(kb);
                    on_memory(kb);
                }
                true
            });
        }
        if let Some(content) = view.user_content_manager() {
            content.register_script_message_handler(WATCH_HANDLER, Some(WORLD));
            content.add_script(&UserScript::for_world(
                WATCH_SCRIPT,
                UserContentInjectedFrames::AllFrames,
                UserScriptInjectionTime::Start,
                WORLD,
                &[],
                &[],
            ));
            let seen = Rc::clone(&seen);
            content.connect_script_message_received(Some(WATCH_HANDLER), move |_, value| {
                let Ok(v) = serde_json::from_str::<serde_json::Value>(&value.to_str()) else {
                    return;
                };
                let mut s = seen.borrow_mut();
                if v["typed"].as_bool() == Some(true) {
                    s.typed = true;
                }
                let (Some(frame), Some(playing)) = (v["frame"].as_str(), v["playing"].as_bool())
                else {
                    return;
                };
                if playing {
                    s.media.insert(frame.to_owned());
                } else {
                    s.media.remove(frame);
                }
            });
        }
        TabWatch {
            seen,
            view: view.downgrade(),
        }
    }

    /// The assistant set a value in the page (Task 45m's `set_value` calls
    /// this): it counts as typed text.
    pub fn value_set(&self) {
        self.seen.borrow_mut().typed = true;
    }

    /// The last memory report of the tab's web process, in kB.
    pub fn memory_kb(&self) -> Option<u64> {
        self.seen.borrow().memory_kb
    }

    /// [`put_to_sleep`] is asking the page.
    pub fn asking(&self) -> bool {
        self.seen.borrow().asking
    }

    /// The tab as the policy sees it. A tab being asked counts as going to
    /// sleep, so the policy doesn't pick another in its place meanwhile.
    /// `assistant` (45g), `pinned` and `paired` (45c) are the caller's to set.
    pub fn state(&self, id: TabId, front: bool, last_shown_ms: u64) -> TabState {
        let s = self.seen.borrow();
        let view = self.view.upgrade();
        let capturing = view.as_ref().is_some_and(|v| {
            [
                v.camera_capture_state(),
                v.microphone_capture_state(),
                v.display_capture_state(),
            ]
            .iter()
            .any(|c| *c != MediaCaptureState::None)
        });
        let sound = view.as_ref().is_some_and(|v| v.is_playing_audio());
        TabState {
            id,
            awake: view.is_some() && !s.asking,
            front,
            last_shown_ms,
            playing: sound || !s.media.is_empty(),
            assistant: false,
            asks_before_close: s.asks_before_close,
            capturing,
            uploading: s.uploads > 0,
            typed: s.typed,
            pinned: false,
            paired: false,
        }
    }
}

/// What is kept of a sleeping tab.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SleptTab {
    pub url: String,
    pub title: String,
    /// `WebView::session_state`, serialized: the back and forward lists.
    pub state: Vec<u8>,
}

/// Keeps the view's page and history.
pub fn save(view: &WebView) -> SleptTab {
    SleptTab {
        url: view.uri().map(|u| u.to_string()).unwrap_or_default(),
        title: view.title().map(|t| t.to_string()).unwrap_or_default(),
        state: view
            .session_state()
            .and_then(|s| s.serialize())
            .map(|b| b.to_vec())
            .unwrap_or_default(),
    }
}

/// Ends the view's web process, so its memory comes back at once. Closing
/// the view alone is not enough: WebKit keeps a closed page's process in its
/// process cache for later pages of the same site (Task 45f saw it live on).
/// Never for a view that shares its process with another awake tab: a popup
/// and its opener. (A site's shared and service workers don't run in a
/// page's process: Task 45f's test ends one tab's process and the other
/// tab's workers go on.)
pub fn end_process(view: &WebView) {
    view.terminate_web_process();
}

/// What [`put_to_sleep`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Asleep: the caller takes the view out of the window and drops it.
    Slept(SleptTab),
    /// It stays awake (it asked before closing, didn't answer, or came to the
    /// front meanwhile).
    Stays,
}

/// Puts a tab to sleep: asks the page, then keeps its history and, with
/// `end`, ends its process ([`end_process`] says when not to). `in_back` is
/// asked again once the page answers: a tab that came to the front meanwhile
/// stays. `done` runs once, from the main loop.
pub fn put_to_sleep(
    view: &WebView,
    watch: &TabWatch,
    end: bool,
    in_back: impl Fn() -> bool + 'static,
    done: impl FnOnce(Outcome) + 'static,
) {
    if watch.asking() {
        glib::idle_add_local_once(move || done(Outcome::Stays));
        return;
    }
    watch.seen.borrow_mut().asking = true;
    let watch = watch.clone();
    let weak = view.downgrade();
    ask_to_close(view, move |answer| {
        watch.seen.borrow_mut().asking = false;
        let outcome = match (answer, weak.upgrade()) {
            (Answer::Closes, Some(view)) if in_back() => {
                let slept = save(&view);
                if end {
                    end_process(&view);
                }
                Outcome::Slept(slept)
            }
            (Answer::AsksBeforeClose, _) => {
                watch.seen.borrow_mut().asks_before_close = true;
                Outcome::Stays
            }
            _ => Outcome::Stays,
        };
        done(outcome);
    });
}

/// Brings a sleeping tab's history into a new view and loads its page again.
/// A page that came from a form (its request is a POST, or WebKit calls it
/// `FormResubmitted`) is not loaded: `on_resubmit` runs, and the chrome shows
/// [`Note::Resubmit`] with Reload, which sends it ([`send_again`]).
pub fn restore(view: &WebView, slept: &SleptTab, on_resubmit: impl FnOnce() + 'static) {
    let handler: Rc<RefCell<Option<SignalHandlerId>>> = Rc::default();
    let on_resubmit = RefCell::new(Some(on_resubmit));
    {
        let handler_in = Rc::clone(&handler);
        let id = view.connect_decide_policy(move |view, decision, kind| {
            if kind != PolicyDecisionType::NavigationAction {
                return false;
            }
            // Only the first navigation: the one this restore starts.
            if let Some(id) = handler_in.borrow_mut().take() {
                view.disconnect(id);
            }
            // WebKit calls this navigation BackForward and sends the POST again
            // (Task 45f saw it): the request's method tells.
            let resubmit = decision
                .downcast_ref::<NavigationPolicyDecision>()
                .and_then(|d| d.navigation_action())
                .is_some_and(|a| {
                    let post = a
                        .request()
                        .and_then(|r| r.http_method())
                        .is_some_and(|m| !m.eq_ignore_ascii_case("GET"));
                    post || a.navigation_type() == NavigationType::FormResubmitted
                });
            if !resubmit {
                return false;
            }
            decision.ignore();
            if let Some(f) = on_resubmit.borrow_mut().take() {
                f();
            }
            true
        });
        *handler.borrow_mut() = Some(id);
    }
    if !slept.state.is_empty() {
        let bytes = glib::Bytes::from(slept.state.as_slice());
        view.restore_session_state(&WebViewSessionState::new(&bytes));
        if let Some(item) = view.back_forward_list().and_then(|l| l.current_item()) {
            view.go_to_back_forward_list_item(&item);
            return;
        }
    }
    if !slept.url.is_empty() {
        view.load_uri(&slept.url);
    }
}

/// Reload on a [`Note::Resubmit`] tab: the person chose to send the form
/// again. (The view has loaded nothing yet, so its own reload does nothing.)
pub fn send_again(view: &WebView) {
    if let Some(item) = view.back_forward_list().and_then(|l| l.current_item()) {
        view.go_to_back_forward_list_item(&item);
    }
}

/// Stops a page that went over the limit in the back: ends its process and
/// shows [`stopped_page`] in its place (the chrome shows [`Note::Stopped`]).
pub fn stop(view: &WebView) {
    let url = view.uri().map(|u| u.to_string()).unwrap_or_default();
    end_process(view);
    view.load_alternate_html(&stopped_page(&url), &url, None);
}

/// How a page answered [`ask_to_close`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// It may close: put it to sleep.
    Closes,
    /// It asks before closing (its `beforeunload` wanted a question): it
    /// stays awake, and nobody was asked.
    AsksBeforeClose,
    /// No answer in [`ANSWER_WAIT`]: it stays awake for now.
    NoAnswer,
}

const ASKING: &str = "pikko-browser-sleep-asking";

/// The view is being asked by [`ask_to_close`]: its `close` signal is the
/// answer, not the page closing itself.
pub fn is_asking(view: &WebView) -> bool {
    // SAFETY: ASKING is only ever set to a bool, by ask_to_close.
    unsafe { view.data::<bool>(ASKING).is_some() }
}

type Done = Box<dyn FnOnce(Answer)>;

struct Asking {
    done: Option<Done>,
    handlers: Vec<SignalHandlerId>,
    timer: Option<SourceId>,
}

/// Asks the page whether it may close (`try_close`, which runs its
/// `beforeunload`), never showing the person a question. `done` runs once,
/// from the main loop, with the answer. The view is left as it was.
pub fn ask_to_close(view: &WebView, done: impl FnOnce(Answer) + 'static) {
    if is_asking(view) {
        glib::idle_add_local_once(move || done(Answer::NoAnswer));
        return;
    }
    let asking = Rc::new(RefCell::new(Asking {
        done: Some(Box::new(done)),
        handlers: Vec::new(),
        timer: None,
    }));
    let finish = {
        let asking = Rc::clone(&asking);
        let weak = view.downgrade();
        Rc::new(move |answer: Answer| {
            let (done, handlers, timer) = {
                let mut a = asking.borrow_mut();
                (
                    a.done.take(),
                    std::mem::take(&mut a.handlers),
                    a.timer.take(),
                )
            };
            let Some(done) = done else { return };
            if let Some(view) = weak.upgrade() {
                for h in handlers {
                    view.disconnect(h);
                }
                // SAFETY: the same key and type as is_asking reads.
                let _ = unsafe { view.steal_data::<bool>(ASKING) };
            }
            if let Some(t) = timer {
                t.remove();
            }
            // Out of the signal: `done` may close the view.
            glib::idle_add_local_once(move || done(answer));
        })
    };

    // SAFETY: is_asking reads this key as a bool.
    unsafe { view.set_data(ASKING, true) };
    let on_close = {
        let finish = Rc::clone(&finish);
        view.connect_close(move |_| finish(Answer::Closes))
    };
    let on_dialog = {
        let finish = Rc::clone(&finish);
        view.connect_script_dialog(move |_, dialog| {
            if dialog.dialog_type() != ScriptDialogType::BeforeUnloadConfirm {
                return false;
            }
            // Stay on the page, and show nobody a question.
            dialog.confirm_set_confirmed(false);
            finish(Answer::AsksBeforeClose);
            true
        })
    };
    let timer = {
        let asking = Rc::clone(&asking);
        glib::timeout_add_local_once(ANSWER_WAIT, move || {
            // This source is ending: finish must not remove it again.
            asking.borrow_mut().timer = None;
            finish(Answer::NoAnswer);
        })
    };
    {
        let mut a = asking.borrow_mut();
        a.handlers.extend([on_close, on_dialog]);
        a.timer = Some(timer);
    }
    view.try_close();
}

/// Watches a view for WebKit stopping its page at the memory limit (it does
/// not with [`memory_pressure_settings`], whose kill threshold is 0; kept in
/// case a build of WebKit kills anyway): the view then shows
/// [`stopped_page`] and `stopped` runs. Every other ending, our own included
/// (TerminatedByApi), is left alone.
pub fn on_stopped(view: &WebView, stopped: impl Fn(&WebView) + 'static) -> SignalHandlerId {
    view.connect_web_process_terminated(move |view, reason| {
        if reason != WebProcessTerminationReason::ExceededMemoryLimit {
            return;
        }
        let url = view.uri().map(|u| u.to_string()).unwrap_or_default();
        view.load_alternate_html(&stopped_page(&url), &url, None);
        stopped(view);
    })
}

/// The page shown in place of a page that was stopped: static, with no
/// script; "Reload" is a plain link to the page's own address (http and https
/// only).
pub fn stopped_page(url: &str) -> String {
    let reload = if url.starts_with("https://") || url.starts_with("http://") {
        format!(r#"<p><a href="{}">{RELOAD}</a></p>"#, escape(url))
    } else {
        String::new()
    };
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\">\
         <meta http-equiv=\"Content-Security-Policy\" \
         content=\"default-src 'none'; style-src 'unsafe-inline'\">\
         <title>Page stopped</title>\
         <style>body{{font:16px/1.5 sans-serif;margin:4em auto;max-width:32em;padding:0 1em}}\
         a{{display:inline-block;padding:.4em 1.2em;border:1px solid #888;border-radius:6px;\
         text-decoration:none;color:inherit}}</style></head>\
         <body><p>{STOPPED}</p>{reload}</body></html>"
    )
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopped_page_has_the_words_and_a_reload_link() {
        let page = stopped_page("https://example.com/a?b=1&c=\"x\"");
        assert!(page.contains(STOPPED));
        assert!(
            page.contains(r#"<a href="https://example.com/a?b=1&amp;c=&quot;x&quot;">Reload</a>"#)
        );
        assert!(!page.contains("<script"));
    }

    #[test]
    fn stopped_page_links_only_web_addresses() {
        for url in ["javascript:alert(1)", "file:///etc/passwd", ""] {
            let page = stopped_page(url);
            assert!(page.contains(STOPPED));
            assert!(!page.contains("<a "), "{url}");
        }
    }

    #[test]
    fn notes_are_the_designs_words() {
        assert_eq!(Note::Reloaded.text(), "Reloaded to save memory");
        assert_eq!(
            Note::Stopped.text(),
            "This page used too much memory, so it was stopped."
        );
        assert_eq!(Note::Heavy.text(), "This page is using a lot of memory");
        assert_eq!(Note::Resubmit.text(), "Reload to send the form again?");
    }
}
