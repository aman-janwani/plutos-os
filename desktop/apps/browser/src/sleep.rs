//! Tabs that sleep, and pages that use too much memory (design section 5).
//!
//! The decision is `pikko_browser_core::SleepPolicy`; this file does it to a
//! WebKit view:
//! - [`ask_to_close`] asks the page first (`try_close`). A page that asks
//!   before closing (something typed and unsent) answers no and stays awake.
//! - [`save`] keeps the tab's history (`session_state`); [`end_process`]
//!   frees its web process, and the caller closes the view.
//! - [`restore`] brings the history back into a new view and reloads its page;
//!   the chrome shows [`Note::Reloaded`] ("Reloaded to save memory").
//! - [`page_context`] gives each web process a memory limit with WebKit's kill
//!   threshold. A page past it is stopped; [`on_stopped`] shows
//!   [`stopped_page`] in its place ("This page used too much memory, so it
//!   was stopped." with Reload).
//!
//! Task 45c's tab list calls these: it runs the policy every [`TICK`] and on
//! every tab change, and its own `close` handler (a page's `window.close()`)
//! leaves a view alone while [`is_asking`] is true.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk4::glib::{self, SignalHandlerId, SourceId};
use webkit6::prelude::*;
use webkit6::{
    MemoryPressureSettings, ScriptDialogType, WebContext, WebProcessTerminationReason, WebView,
    WebViewSessionState,
};

/// How often the browser looks at its tabs and at memory (and at once when a
/// tab opens or comes to the front).
pub const TICK: Duration = Duration::from_secs(15);

/// The most memory one web process may use, in MB. Task 45k may change it.
pub const WEB_PROCESS_LIMIT_MB: u32 = 1024;

/// The share of the limit at which WebKit stops the page (1.0: at the limit).
/// WebKit first frees what it can at its own conservative (0.33) and strict
/// (0.5) thresholds.
pub const KILL_THRESHOLD: f64 = 1.0;

/// How often each web process measures itself, in seconds (WebKit's default
/// is 30: a page growing fast could take gigabytes first).
pub const POLL_INTERVAL_S: f64 = 5.0;

/// How long a page has to answer [`ask_to_close`]. A page that is stuck
/// stays awake this time.
pub const ANSWER_WAIT: Duration = Duration::from_secs(3);

/// The note on a tab that was woken: its page was loaded again.
pub const RELOADED: &str = "Reloaded to save memory";
/// What a stopped page says.
pub const STOPPED: &str = "This page used too much memory, so it was stopped.";
/// The button on a stopped page.
pub const RELOAD: &str = "Reload";

/// A note the chrome shows on a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    /// The tab slept and its page was loaded again.
    Reloaded,
    /// WebKit stopped the page at its memory limit.
    Stopped,
}

impl Note {
    pub fn text(self) -> &'static str {
        match self {
            Note::Reloaded => RELOADED,
            Note::Stopped => STOPPED,
        }
    }
}

/// The memory limit of every web process of the page context.
pub fn memory_pressure_settings() -> MemoryPressureSettings {
    let mut s = MemoryPressureSettings::new();
    s.set_memory_limit(WEB_PROCESS_LIMIT_MB);
    s.set_kill_threshold(KILL_THRESHOLD);
    s.set_poll_interval(POLL_INTERVAL_S);
    s
}

/// The pages' web context, with [`memory_pressure_settings`]. The setting can
/// only be given when the context is made, so Task 45b's `PageViews::new`
/// makes its context here.
pub fn page_context() -> WebContext {
    WebContext::builder()
        .memory_pressure_settings(&memory_pressure_settings())
        .build()
}

/// What is kept of a sleeping tab.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SleptTab {
    pub url: String,
    pub title: String,
    /// `WebView::session_state`, serialized: the back and forward lists.
    pub state: Vec<u8>,
}

/// Keeps the view's page and history. The caller then ends its process
/// ([`end_process`]) and closes the view (drops it and takes it out of the
/// window).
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

/// Ends the view's web process, so its memory comes back at once; call it
/// after [`save`] and before closing the view. Closing the view alone is not
/// enough: WebKit keeps a closed page's process in its process cache for
/// later pages of the same site (Task 45f saw it live on). Never for a view
/// that shares its process with another tab (one it opened with a target, or
/// the one that opened it): that tab's page would end too.
pub fn end_process(view: &WebView) {
    view.terminate_web_process();
}

/// Brings a sleeping tab's history into a new view and loads its page again.
pub fn restore(view: &WebView, slept: &SleptTab) {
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

/// Watches a view for WebKit stopping its page at the memory limit: the
/// view then shows [`stopped_page`] and `stopped` runs (the chrome shows
/// [`Note::Stopped`]). A crash for another reason is left to the caller.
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

/// The page shown in place of a page WebKit stopped: static, with no script;
/// "Reload" is a plain link to the page's own address (http and https only).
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
    }
}
