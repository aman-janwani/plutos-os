//! Test hooks only, never in a packaged build: the rig drives the browser
//! through a folder (`PIKKO_BROWSER_TEST_CONTROL`). Each `NNNN.json` put there
//! is one call, as the chrome sends it (`{"call": "browser_tab", ...}`), or a
//! test step (`{"test": "click", "id": "<element id>"}`, run in a script
//! world of the test's own, never the page's). The answer goes to
//! `NNNN.reply` as `{"ok": ..., "err": ...}`, and `state.json` holds what
//! the browser shows after every change.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk4::glib;
use gtk4::prelude::*;
use pikko_app_bridge::{AppId, decode};
use serde_json::{Value, json};
use webkit6::prelude::*;

use crate::bridge::{self, Chrome};
use crate::tabs::PageTabs;

fn write(path: &Path, text: &str) {
    let tmp = path.with_extension("tmp-write");
    if std::fs::write(&tmp, text)
        .and_then(|()| std::fs::rename(&tmp, path))
        .is_err()
    {
        eprintln!(
            "pikko-browser: test hooks could not write {}",
            path.display()
        );
    }
}

struct Ctl {
    dir: PathBuf,
    app: glib::WeakRef<gtk4::Application>,
    tabs: Weak<PageTabs>,
    restart: Cell<bool>,
    /// When this process started (changes when the browser restarts itself).
    started: u128,
}

impl Ctl {
    fn write_state(&self) {
        let Some(tabs) = self.tabs.upgrade() else {
            return;
        };
        let state = tabs.state();
        let list: Vec<Value> = state
            .tabs
            .iter()
            .map(|t| {
                let id = pikko_browser_core::tabs::TabId(t.id);
                let back = tabs.back_urls(id);
                let asks = tabs.states().iter().any(|s| s.id == id && s.asks_before_close);
                json!({"id": t.id, "url": t.url, "title": t.title, "loading": t.loading, "back": back, "asks": asks})
            })
            .collect();
        let windows = self.app.upgrade().map_or(0, |a| a.windows().len());
        let v = json!({
            "tabs": list,
            "front": state.front,
            "restart": self.restart.get(),
            "windows": windows,
            "resend": tabs.pending_resend(),
            "started": self.started.to_string(),
        });
        write(&self.dir.join("state.json"), &v.to_string());
    }

    fn poll(&self) {
        let Ok(rd) = std::fs::read_dir(&self.dir) else {
            return;
        };
        let mut calls: Vec<PathBuf> = rd
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.extension().is_some_and(|x| x == "json")
                    && p.file_name().is_some_and(|n| n != "state.json")
            })
            .collect();
        calls.sort();
        for path in calls {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let _ = std::fs::remove_file(&path);
            let answer = self.run(&text);
            let reply = match answer {
                Ok(v) => json!({"ok": v, "err": null}),
                Err(e) => json!({"ok": null, "err": e}),
            };
            write(&path.with_extension("reply"), &reply.to_string());
        }
    }

    fn run(&self, text: &str) -> Result<Value, String> {
        let tabs = self.tabs.upgrade().ok_or("gone")?;
        let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if let Some(step) = v.get("test").and_then(Value::as_str) {
            return match step {
                "click" => {
                    let id = v
                        .get("id")
                        .and_then(Value::as_str)
                        .ok_or("click needs an id")?;
                    let view = tabs.view(tabs.front()).ok_or("no front tab")?;
                    let script = format!("document.getElementById({}).click()", Value::from(id));
                    view.evaluate_javascript(
                        &script,
                        Some("plutos-test"),
                        None,
                        None::<&gtk4::gio::Cancellable>,
                        |r| {
                            if let Err(e) = r {
                                eprintln!("pikko-browser: test click: {e}");
                            }
                        },
                    );
                    Ok(Value::Null)
                }
                "back" => {
                    let view = tabs.view(tabs.front()).ok_or("no front tab")?;
                    view.go_back();
                    Ok(Value::Null)
                }
                "reload" => {
                    let view = tabs.view(tabs.front()).ok_or("no front tab")?;
                    view.reload();
                    Ok(Value::Null)
                }
                other => Err(format!("no test step {other}")),
            };
        }
        let raw = json!({"id": 1, "body": v}).to_string();
        let env = decode(AppId::Browser, &raw).map_err(|e| e.to_string())?;
        bridge::handle(&tabs, env.body)
    }
}

pub fn start(dir: PathBuf, app: &gtk4::Application, tabs: &Rc<PageTabs>, chrome: &Rc<Chrome>) {
    let ctl = Rc::new(Ctl {
        dir,
        app: app.downgrade(),
        tabs: Rc::downgrade(tabs),
        restart: Cell::new(false),
        started: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
    });
    let c = ctl.clone();
    chrome.listen(move |event, data| {
        if event == "browser_update" {
            c.restart.set(
                data.get("restart")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            );
        }
        if matches!(event, "browser_state" | "browser_update" | "browser_resend") {
            c.write_state();
        }
    });
    let c = ctl.clone();
    glib::timeout_add_local(Duration::from_millis(100), move || {
        c.poll();
        glib::ControlFlow::Continue
    });
    // Windows come and go without a tab change.
    let c = ctl;
    glib::timeout_add_local(Duration::from_millis(500), move || {
        c.write_state();
        glib::ControlFlow::Continue
    });
}
