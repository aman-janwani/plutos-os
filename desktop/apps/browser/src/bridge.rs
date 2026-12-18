//! The chrome's calls, checked: one message from the chrome's page through
//! the app bridge's decode (size, exact shape, the browser's own namespaces)
//! into a [`Command`] for the window. Nothing a page in a tab sends ever
//! reaches this: page views have no message handler.
//!
//! The window takes its own commands ([`Command`]); the tab strip's, the
//! address bar's suggestions, the first-run choice, the restart and the
//! resend answer (Task 45c) go to [`handle`].

use std::cell::RefCell;
use std::rc::Rc;

use pikko_app_bridge::{AppCall, AppEnvelope, AppId, Reply, TabOp, decode};
use pikko_bridge::Rect;
use pikko_browser_core::tabs::TabId;
use pikko_web_host::view::{id_of, refused_with};
use serde_json::Value;

use crate::restore;
use crate::tabs::PageTabs;

/// What the chrome asked the window to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// The chrome has drawn: answer with the state.
    Ready,
    /// Open what was typed in the address bar.
    Navigate(String),
    Back,
    Forward,
    Reload,
    Stop,
    /// The page area moved or changed size.
    PageArea(Rect),
    /// Start Firefox (the refusal screen).
    OpenFirefox,
    /// The app frame's own calls (`app_ready`, `app_set_title`, ...).
    App(AppCall),
}

/// Words for a call the browser does not take.
pub const NOT_UNDERSTOOD: &str = "I didn't understand that request.";
/// Until Task 45c brings search and short addresses.
pub const FULL_ADDRESS: &str = "Type a full web address, starting with https://.";
/// Said to every page call while the sandbox check has failed.
pub const REFUSED: &str = "This computer can't run web pages safely.";
/// Why, under [`REFUSED`] (the chrome's refusal screen says the same).
pub const REFUSED_WHY: &str = "Plutos Browser opens a page only inside a safe space of its own, and it can't make one here. Firefox can still open the web.";
/// The refusal screen's button.
pub const OPEN_FIREFOX: &str = "Open Firefox";
/// Said to a page call while the start-up sandbox check runs.
pub const CHECKING: &str = "Plutos Browser is still checking that it can open pages safely.";
/// The refusal screen's button, when there is no Firefox (Task 45j's words).
pub const NO_FIREFOX: &str = "Firefox isn't installed.";

/// Decodes one raw message from the chrome: `Ok((id, command))`, or the
/// reply that refuses it (counted as a bridge error).
pub fn command(raw: Option<&str>) -> Result<(u32, Command), Reply> {
    let Some(raw) = raw else {
        return Err(refused_with(0, NOT_UNDERSTOOD.into()));
    };
    let AppEnvelope { id, body, .. } =
        decode(AppId::Browser, raw).map_err(|e| refused_with(id_of(raw), e.words()))?;
    let cmd = match body {
        AppCall::BrowserReady => Command::Ready,
        AppCall::BrowserNavigate { input } => Command::Navigate(input),
        AppCall::BrowserBack => Command::Back,
        AppCall::BrowserForward => Command::Forward,
        AppCall::BrowserReload => Command::Reload,
        AppCall::BrowserStop => Command::Stop,
        AppCall::BrowserPageArea { rect } => Command::PageArea(rect),
        AppCall::BrowserOpenFirefox => Command::OpenFirefox,
        other => Command::App(other),
    };
    Ok((id, cmd))
}

/// One listener for the chrome's events.
type Listener = Rc<dyn Fn(&str, &Value)>;

/// The events the chrome is sent (`browser_state`, `browser_first_run`,
/// `browser_update`): to its view, and in test-hooks builds to the rig.
#[derive(Default)]
pub struct Chrome {
    listeners: RefCell<Vec<Listener>>,
}

impl Chrome {
    pub fn new() -> Rc<Chrome> {
        Rc::new(Chrome::default())
    }

    pub fn listen(&self, f: impl Fn(&str, &Value) + 'static) {
        self.listeners.borrow_mut().push(Rc::new(f));
    }

    pub fn emit(&self, event: &str, data: Value) {
        let listeners: Vec<_> = self.listeners.borrow().clone();
        for l in listeners {
            l(event, &data);
        }
    }
}

/// Answers one call from the chrome.
pub fn handle(tabs: &Rc<PageTabs>, call: AppCall) -> Result<Value, String> {
    tabs.note_input();
    match call {
        AppCall::BrowserNavigate { input } => tabs.navigate(&input).map(|()| Value::Null),
        AppCall::BrowserTab { op } => {
            tab_op(tabs, op);
            Ok(Value::Null)
        }
        AppCall::BrowserSuggest { text } => {
            serde_json::to_value(tabs.suggest(&text)).map_err(|e| e.to_string())
        }
        AppCall::BrowserFirstRun { engine } => tabs.choose_engine(&engine).map(|()| Value::Null),
        AppCall::BrowserRestart => {
            restore::restart_when_pages_allow(tabs);
            Ok(Value::Null)
        }
        AppCall::BrowserResend { send } => {
            tabs.resend(send);
            Ok(Value::Null)
        }
        _ => Err("This app can't do that.".into()),
    }
}

fn tab_op(tabs: &Rc<PageTabs>, op: TabOp) {
    match op {
        TabOp::New => {
            let front = tabs.front();
            tabs.open_tab("", (front != TabId(0)).then_some(front), true);
        }
        TabOp::Close { id } => tabs.close(TabId(id)),
        TabOp::Switch { id } => tabs.switch(TabId(id)),
        TabOp::Move { id, to } => tabs.move_to(TabId(id), to as usize),
        TabOp::Reopen => {
            tabs.reopen();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chrome_calls_become_commands() {
        let (id, cmd) = command(Some(
            r#"{"id":4,"body":{"call":"browser_navigate","args":{"input":"https://example.com/"}}}"#,
        ))
        .unwrap();
        assert_eq!(id, 4);
        assert_eq!(cmd, Command::Navigate("https://example.com/".into()));
        let (_, cmd) = command(Some(
            r#"{"id":5,"body":{"call":"browser_page_area","args":{"rect":{"x":0,"y":52,"width":800,"height":500}}}}"#,
        ))
        .unwrap();
        assert_eq!(
            cmd,
            Command::PageArea(Rect {
                x: 0,
                y: 52,
                width: 800,
                height: 500
            })
        );
    }

    #[test]
    fn another_apps_call_is_refused_with_its_id() {
        let refused = command(Some(r#"{"id":9,"body":{"call":"notes_list"}}"#)).unwrap_err();
        assert_eq!(refused.id, 9);
        assert!(refused.err.is_some());
        assert!(command(None).is_err());
        assert!(command(Some("not json")).is_err());
    }
}
