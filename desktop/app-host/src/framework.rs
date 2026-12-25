//! The host's side of a framework app: one in its own folder
//! (`desktop/apps/<name>`), whose backend decodes and answers its own calls.
//!
//! A page's message is routed first (`plutos_app::route`): the host's own
//! calls, `app_*` and `pap_*`, are decoded by the bridge with only `App` and
//! `Pap` allowed ([`decode_shared`]) and answered as for every app; a call in
//! a namespace the app owns goes to its backend; anything else is refused.
//! The apps on the old path may not use a framework app's namespaces.
//!
//! The separate `pikko-browser` and `pikko-camera` programs don't link the
//! registry: they decode with the bridge alone, which knows no framework
//! app's calls, so they refuse one as an unknown call ("I didn't understand
//! that request.").

use std::rc::Rc;

use async_trait::async_trait;
use pikko_app_bridge::{
    AppCall, AppEnvelope, AppError, AppId, Reply, decode, decode_shared, max_message_bytes,
};
use pikko_web_host::view::{self, refused_with};
use plutos_app::registry::Entry;
use plutos_app::{CallError, Host, Target, owner_prefix, route};
use serde_json::{Value, json};

use crate::backend::{AppBackend, AppCtx};
use crate::window::{AppEnv, AppWindow, WindowHandle, shared_call};

/// A framework app's backend as the window sees it: every policy the
/// default. Its calls never come here; its own backend
/// (`AppEnv::framework`) answers them.
pub struct FrameworkBackend;

#[async_trait(?Send)]
impl AppBackend for FrameworkBackend {
    async fn handle(&self, _call: AppCall, _ctx: &AppCtx) -> Result<Value, String> {
        Err(CallError::NotAllowed(String::new()).words())
    }
}

/// A framework app's message, checked.
#[derive(Debug)]
pub enum Framed {
    /// One of the host's own calls, decoded by the bridge.
    Shared(AppEnvelope),
    /// A call for the app's backend, in its namespace `ns`; `body` is
    /// `{"call": …, "args": …}`.
    Own {
        id: u32,
        ns: &'static str,
        body: Value,
    },
}

/// Routes and checks one raw message from a page of the framework app
/// `entry`.
pub fn route_framework(entry: &Entry, raw: &str) -> Result<Framed, CallError> {
    let routed = route(raw, entry.owns)?;
    match routed.target {
        Target::Shared => decode_shared(raw, entry.pap)
            .map(Framed::Shared)
            .map_err(from_bridge),
        Target::Own { ns, body } => Ok(Framed::Own {
            id: routed.id,
            ns,
            body,
        }),
    }
}

/// Decodes one raw message from a page of the built-in app `app`, on the old
/// path. Its size is held to the bridge's cap first, before anything reads
/// it; then a call in a namespace a framework app owns is refused: the old
/// path never answers one, whatever it still decodes.
pub fn decode_legacy(app: AppId, raw: &str) -> Result<AppEnvelope, CallError> {
    if raw.len() > max_message_bytes(app) {
        return Err(CallError::TooLarge);
    }
    if let Some(call) = framework_call(raw) {
        return Err(CallError::NotAllowed(call));
    }
    decode(app, raw).map_err(from_bridge)
}

/// The call `raw` names, when a framework app owns its namespace. Only a
/// message that mentions one of those namespaces is read for it.
fn framework_call(raw: &str) -> Option<String> {
    let apps = pikko_apps_registry::APPS;
    let mentioned = apps
        .iter()
        .flat_map(|e| e.owns)
        .any(|ns| raw.contains(&format!("\"{ns}_")));
    if !mentioned {
        return None;
    }
    let v: Value = serde_json::from_str(raw).ok()?;
    let call = v.get("body")?.get("call")?.as_str()?;
    apps.iter()
        .any(|e| owner_prefix(call, e.owns).is_some())
        .then(|| call.to_owned())
}

/// The bridge's refusal in the framework's words (they are the same words).
fn from_bridge(e: AppError) -> CallError {
    match e {
        AppError::TooLarge => CallError::TooLarge,
        AppError::Malformed(why) => CallError::Malformed(why),
        AppError::NotAllowed(ns) => CallError::NotAllowed(format!("{ns:?}")),
    }
}

/// A window's page, as a framework app sends it events.
struct PageHost(WindowHandle);

impl Host for PageHost {
    fn emit(&self, event: &str, data: Value) {
        self.0
            .emit(&json!({ "event": event, "data": data }).to_string());
    }

    fn is_open(&self) -> bool {
        self.0.has_page()
    }
}

/// What a framework app's backend is handed with a call from `win`'s page:
/// the window's number, and a way to tell its page things, now or later.
pub fn page_ctx(win: &AppWindow) -> plutos_app::AppCtx {
    plutos_app::AppCtx::new(win.id, Rc::new(PageHost(win.handle())))
}

/// One message from a page of `win`, as the framework app `entry`. A refused
/// message is counted and replies `{err}`.
pub async fn handle(env: &Rc<AppEnv>, win: &Rc<AppWindow>, entry: &Entry, raw: &str) -> Reply {
    let framed = match route_framework(entry, raw) {
        Ok(f) => f,
        Err(e) => {
            gtk4::glib::g_debug!("pikko-app", "refused: {e}");
            return refused_with(view::id_of(raw), e.words());
        }
    };
    match framed {
        Framed::Shared(AppEnvelope { id, body, tab }) => shared_call(env, win, id, body, tab).await,
        Framed::Own { id, ns, body } => {
            // Only this process's own app has a backend here.
            let Some(app) = env
                .framework
                .as_deref()
                .filter(|_| env.app.app_id() == entry.id)
            else {
                return refused_with(id, CallError::NotAllowed(ns.to_owned()).words());
            };
            let ctx = page_ctx(win);
            // The page listens by now: a second launch asked for since its
            // `app_ready` comes first.
            if !win.page_ready.replace(true)
                && let Some(launch) = win.app_launch.take()
            {
                app.launched_again(launch, &ctx);
            }
            match app.call(ns, &body, &ctx) {
                Ok(running) => match running.await {
                    Ok(value) => Reply::ok(id, value),
                    Err(message) => Reply::err(id, message),
                },
                Err(e) => {
                    gtk4::glib::g_debug!("pikko-app", "refused: {e}");
                    refused_with(id, e.words())
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use pikko_app_bridge::MAX_PAP_MESSAGE_BYTES;

    use super::*;

    fn msg(call: &str) -> String {
        format!(r#"{{"id":4,"body":{{"call":"{call}"}}}}"#)
    }

    fn with_args(call: &str, args: &str) -> String {
        format!(r#"{{"id":4,"body":{{"call":"{call}","args":{args}}}}}"#)
    }

    /// The pilot, as the registry has it.
    fn pilot() -> &'static Entry {
        pikko_apps_registry::find("monitor").expect("the System monitor is in the registry")
    }

    #[test]
    fn legacy_apps_cant_use_framework_namespaces() {
        for app in [AppId::Notes, AppId::Files, AppId::Calculator] {
            for raw in [
                msg("monitor_view"),
                with_args(
                    "monitor_force_quit",
                    r#"{"id":"org.pikkoos.Notes.desktop"}"#,
                ),
                msg("clock_state"),
                with_args("clock_stopwatch", r#"{"press":"start"}"#),
            ] {
                match decode_legacy(app, &raw) {
                    Err(e @ CallError::NotAllowed(_)) => {
                        assert_eq!(e.words(), "This app can't do that.")
                    }
                    other => panic!("{app:?} {raw}: {other:?}"),
                }
            }
        }
        // Their own calls take the old path as before.
        // Too large is too large, whatever it names, before anything reads it.
        let padded = with_args(
            "monitor_view",
            &format!(r#"{{"pad":"{}"}}"#, "x".repeat(MAX_PAP_MESSAGE_BYTES)),
        );
        assert_eq!(
            decode_legacy(AppId::Notes, &padded).unwrap_err(),
            CallError::TooLarge
        );
        // A name written with JSON escapes is refused too (the old path
        // decodes no framework call).
        let escaped = r#"{"id":4,"body":{"call":"monitor\u005fview"}}"#;
        assert!(decode_legacy(AppId::Notes, escaped).is_err());
        assert!(decode_legacy(AppId::Notes, &msg("notes_list")).is_ok());
        assert!(decode_legacy(AppId::Calculator, &msg("app_ready")).is_ok());
        assert!(matches!(
            decode_legacy(AppId::Notes, &msg("calc_grouping")),
            Err(CallError::NotAllowed(_))
        ));
    }

    #[test]
    fn framework_apps_get_app_and_pap_only() {
        let app = pilot();
        assert!(app.pap);
        let shared =
            |entry: &Entry, raw: &str| matches!(route_framework(entry, raw), Ok(Framed::Shared(_)));
        for raw in [
            msg("app_ready"),
            with_args("app_set_title", r#"{"title":"Busy"}"#),
            with_args("app_save_state", r#"{"state":"{}"}"#),
            msg("app_request_close"),
            with_args("pap_open", r#"{"token":"a1"}"#),
            msg("pap_close"),
        ] {
            assert!(shared(app, &raw), "{raw}");
        }
        // Its own namespace goes to it, as `{"call", "args"}`.
        match route_framework(app, &msg("monitor_view")) {
            Ok(Framed::Own { id, ns, body }) => {
                assert_eq!((id, ns), (4, "monitor"));
                assert_eq!(body, serde_json::json!({ "call": "monitor_view" }));
            }
            other => panic!("{other:?}"),
        }
        // Nothing of the old path's: no other app's calls, no assistant, no Office.
        for raw in [
            msg("notes_list"),
            with_args("agent_ask", r#"{"text":"hi"}"#),
            msg("calc_grouping"),
            with_args("office_dirty", r#"{"count":1}"#),
            msg("viewer_info"),
        ] {
            assert!(
                matches!(route_framework(app, &raw), Err(CallError::NotAllowed(_))),
                "{raw}"
            );
        }
        // The host's calls are decoded strictly, and a tab is Office's alone.
        for raw in [
            msg("app_set_title"),
            msg("app_bogus"),
            r#"{"id":4,"body":{"call":"app_ready"},"tab":0}"#.to_owned(),
            r#"{"id":4,"body":{"call":"monitor_view"},"tab":0}"#.to_owned(),
        ] {
            assert!(
                matches!(route_framework(app, &raw), Err(CallError::Malformed(_))),
                "{raw}"
            );
        }
        // An app without PAP rights gets no PAP call; its others still pass.
        let no_pap = Entry { pap: false, ..*app };
        assert!(matches!(
            route_framework(&no_pap, &with_args("pap_open", r#"{"token":"a1"}"#)),
            Err(CallError::NotAllowed(_))
        ));
        assert!(shared(&no_pap, &msg("app_ready")));
    }

    #[test]
    fn max_call_bytes_is_the_bridges() {
        assert_eq!(plutos_app::MAX_CALL_BYTES, pikko_bridge::MAX_MESSAGE_BYTES);
    }
}
