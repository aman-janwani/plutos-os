//! The chrome's calls (`AppCall::Browser*`), from the chrome page and the
//! popover, both in the chrome's context. Decoded for `AppId::Browser`, so a
//! page can make no call outside the `App` and `Browser` namespaces.
//!
//! Task 45b owns this file; the stub here has its `BrowserReady` and
//! `BrowserNavigate` (a full http or https address only, as 45b has until
//! 45c), and 45d's calls.

use std::rc::Rc;

use futures_util::FutureExt;
use gtk4::glib;
use gtk4::prelude::*;
use pikko_app_bridge::{AppCall, AppEnvelope, AppId, BookmarkOp, MenuItem, Popover, Reply, decode};
use pikko_browser_core::Origin;
use pikko_browser_core::bookmarks::BookmarkId;
use pikko_browser_core::zoom;
use pikko_web_host::view::{self, bridge_attach_raw, refused_with};
use serde_json::Value;
use webkit6::WebView;
use webkit6::prelude::*;

use crate::window::Browser;
use crate::{downloads, find, permissions, popover, print, reader};

const GONE: &str = "This window is closing.";

/// Attaches the bridge to a chrome-context view (the chrome or the popover).
pub fn attach(b: &Rc<Browser>, web: &WebView) {
    let weak = Rc::downgrade(b);
    bridge_attach_raw(
        web,
        Rc::new(move |raw| {
            let weak = weak.clone();
            async move {
                match (raw, weak.upgrade()) {
                    (Some(raw), Some(b)) => message(&b, &raw).await,
                    (None, _) => refused_with(0, "I didn't understand that request.".into()),
                    _ => Reply::err(0, GONE.to_owned()),
                }
            }
            .boxed_local()
        }),
    );
}

/// One message from a chrome page.
pub async fn message(b: &Rc<Browser>, raw: &str) -> Reply {
    let AppEnvelope { id, body, .. } = match decode(AppId::Browser, raw) {
        Ok(e) => e,
        Err(e) => {
            glib::g_debug!("pikko-browser", "refused: {e}");
            return refused_with(view::id_of(raw), e.words());
        }
    };
    match call(b, body).await {
        Ok(v) => Reply::ok(id, v),
        Err(message) => Reply::err(id, message),
    }
}

async fn call(b: &Rc<Browser>, body: AppCall) -> Result<Value, String> {
    match body {
        // The app frame's handshake: the browser keeps no page state there.
        AppCall::AppReady => Ok(serde_json::json!({ "state": null })),
        AppCall::BrowserReady => {
            b.emit_state();
            Ok(serde_json::to_value(b.state()).unwrap_or(Value::Null))
        }
        AppCall::AppSetTitle { .. } | AppCall::AppSaveState { .. } => Ok(Value::Null),
        AppCall::AppRequestClose => {
            let w = b.window.clone();
            glib::idle_add_local_once(move || w.close());
            Ok(Value::Null)
        }
        AppCall::BrowserNavigate { input } => {
            let input = input.trim();
            if Origin::from_url(input).is_none() {
                return Err("Type a whole web address, starting with https://.".into());
            }
            popover::close(b);
            // The person typed it: a download from it is theirs.
            b.downloads.approve(input);
            b.page().load_uri(input);
            Ok(Value::Null)
        }
        AppCall::BrowserMenu { item } => menu(b, item),
        AppCall::BrowserBookmark { op } => bookmark(b, op),
        AppCall::BrowserDownloads { op } => downloads::op(b, op),
        AppCall::BrowserFind { text, backwards } => {
            find::search(b, &text, backwards);
            Ok(Value::Null)
        }
        AppCall::BrowserZoom { level } => {
            set_zoom(b, level);
            Ok(Value::Null)
        }
        AppCall::BrowserPermission { allow, remember } => {
            permissions::answer(b, allow, remember);
            Ok(Value::Null)
        }
        _ => Err("That isn't something Plutos Browser does.".into()),
    }
}

fn menu(b: &Rc<Browser>, item: MenuItem) -> Result<Value, String> {
    match item {
        MenuItem::Show => popover::show(b, Popover::Menu),
        MenuItem::Downloads => popover::show(b, Popover::Downloads),
        MenuItem::Bookmarks => popover::show(b, Popover::Bookmarks),
        MenuItem::Close => popover::close(b),
        MenuItem::Find => {
            popover::close(b);
            find::open(b);
        }
        MenuItem::Print => {
            popover::close(b);
            print::print(b);
        }
        MenuItem::Reader => {
            popover::close(b);
            reader::toggle(b);
        }
        MenuItem::ZoomIn => set_zoom(b, zoom::step(b.page().zoom_level(), 1)),
        MenuItem::ZoomOut => set_zoom(b, zoom::step(b.page().zoom_level(), -1)),
        MenuItem::ZoomReset => set_zoom(b, 1.0),
    }
    b.emit_state();
    Ok(Value::Null)
}

/// The front tab's zoom, kept for its site.
fn set_zoom(b: &Rc<Browser>, level: f64) {
    let level = zoom::clamp(level);
    b.page().set_zoom_level(level);
    if let (Some(z), Some(o)) = (&b.zoom, b.page_origin())
        && let Err(e) = z.set(&o, level)
    {
        glib::g_warning!("pikko-browser", "zoom not kept: {e}");
    }
    b.emit_state();
}

fn bookmark(b: &Rc<Browser>, op: BookmarkOp) -> Result<Value, String> {
    let Some(store) = &b.bookmarks else {
        return Err("Bookmarks can't be kept on this computer just now.".into());
    };
    match op {
        BookmarkOp::Toggle => {
            let url = b.page().uri().map(|u| u.to_string()).unwrap_or_default();
            if Origin::from_url(&url).is_none() {
                return Err("Only web pages can be bookmarked.".into());
            }
            match store.list().into_iter().find(|m| m.url == url) {
                Some(m) => store.remove(m.id),
                None => {
                    let title = b.page().title().map(|t| t.to_string()).unwrap_or_default();
                    let title = if title.trim().is_empty() {
                        url.clone()
                    } else {
                        title
                    };
                    store.add(&url, &title);
                }
            }
        }
        BookmarkOp::Remove { id } => store.remove(BookmarkId(id)),
        BookmarkOp::Open { id } => {
            let Some(m) = store.list().into_iter().find(|m| m.id.0 == id) else {
                return Err("That bookmark is gone.".into());
            };
            popover::close(b);
            b.downloads.approve(&m.url);
            b.page().load_uri(&m.url);
        }
    }
    b.emit_state();
    Ok(Value::Null)
}
