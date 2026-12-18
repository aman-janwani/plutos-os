//! The chrome's calls and the events it is sent. Task 45b's bridge decodes
//! the chrome view's messages (`decode(AppId::Browser, raw)`) and hands each
//! call to [`handle`]; Task 45c's calls are the tab strip's, the address
//! bar's suggestions, the first-run choice and the restart.

use std::cell::RefCell;
use std::rc::Rc;

use pikko_app_bridge::{AppCall, TabOp};
use pikko_browser_core::tabs::TabId;
use serde_json::Value;

use crate::restore;
use crate::tabs::PageTabs;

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
