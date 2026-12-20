//! Test rig only (`--features test-hooks`, never packaged): the bus object
//! `/org/pikkoos/BrowserTest1` on the app's own name, which the cc tests
//! drive the browser with (desktop/docker/cc-tests/t_browser_tools.sh).
//!
//! - `State()`: the last `browser_state` event, as JSON.
//! - `Call(envelope)`: a chrome call, as if the chrome page sent it; the reply's JSON.
//! - `Eval(world, script)`: `JSON.stringify` of `script` run in the front
//!   tab, in `world` (empty: the page's own world, which only a test may use).
//! - `Views()`: every web view the window holds: its role, address, whose
//!   context it is in, whether it shows, where, and whether its page's own
//!   scripts may run.
//! - `PIKKO_BROWSER_TEST_POSITION=lat,lon` stands in for a location service.
//! - `ReaderParse()`: runs only reader view's first half (Readability in its
//!   world), and answers the article's title.

use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gio, glib};
use webkit6::WebView;
use webkit6::prelude::*;

use crate::window::Browser;
use crate::{bridge, reader};

pub const PATH: &str = "/org/pikkoos/BrowserTest1";
pub const INTERFACE: &str = "org.pikkoos.BrowserTest1";

const XML: &str = r#"<node>
  <interface name="org.pikkoos.BrowserTest1">
    <method name="State"><arg name="json" type="s" direction="out"/></method>
    <method name="Call">
      <arg name="envelope" type="s" direction="in"/>
      <arg name="reply" type="s" direction="out"/>
    </method>
    <method name="Eval">
      <arg name="world" type="s" direction="in"/>
      <arg name="script" type="s" direction="in"/>
      <arg name="json" type="s" direction="out"/>
    </method>
    <method name="Views"><arg name="json" type="s" direction="out"/></method>
    <method name="ReaderParse"><arg name="json" type="s" direction="out"/></method>
  </interface>
</node>"#;

pub fn register(
    b: &Rc<Browser>,
    conn: &gio::DBusConnection,
) -> Result<gio::RegistrationId, glib::Error> {
    let node = gio::DBusNodeInfo::for_xml(XML)?;
    let iface = node
        .lookup_interface(INTERFACE)
        .expect("the interface is in XML");
    let b = b.clone();
    conn.register_object(PATH, &iface)
        .method_call(move |_, _, _, _, method, params, invocation| match method {
            "State" => {
                let json = b.last_state.borrow().clone();
                invocation.return_value(Some(&(json,).to_variant()));
            }
            "Call" => {
                let Some((envelope,)) = params.get::<(String,)>() else {
                    invocation.return_dbus_error("org.freedesktop.DBus.Error.InvalidArgs", "s");
                    return;
                };
                let b = b.clone();
                glib::MainContext::default().spawn_local(async move {
                    let reply = bridge::message(&b, &envelope).await;
                    let json = serde_json::to_string(&reply).unwrap_or_default();
                    invocation.return_value(Some(&(json,).to_variant()));
                });
            }
            "Eval" => {
                let Some((world, script)) = params.get::<(String, String)>() else {
                    invocation.return_dbus_error("org.freedesktop.DBus.Error.InvalidArgs", "ss");
                    return;
                };
                let Some(view) = b.page() else {
                    invocation.return_value(Some(&("null".to_owned(),).to_variant()));
                    return;
                };
                glib::MainContext::default().spawn_local(async move {
                    let wrapped = format!("JSON.stringify((() => {{ return ({script}); }})())");
                    let world = (!world.is_empty()).then_some(world);
                    let json = match view
                        .evaluate_javascript_future(&wrapped, world.as_deref(), None)
                        .await
                    {
                        Ok(v) if v.is_string() => v.to_str().to_string(),
                        Ok(_) => "null".to_owned(),
                        Err(e) => serde_json::json!({ "error": e.to_string() }).to_string(),
                    };
                    invocation.return_value(Some(&(json,).to_variant()));
                });
            }
            "Views" => {
                let json = views(&b).to_string();
                invocation.return_value(Some(&(json,).to_variant()));
            }
            "ReaderParse" => {
                let Some(view) = b.page() else {
                    invocation
                        .return_value(Some(&("{\"error\":\"no tab\"}".to_owned(),).to_variant()));
                    return;
                };
                glib::MainContext::default().spawn_local(async move {
                    let json = match reader::parse(&view).await {
                        Ok(a) => serde_json::json!({ "title": a.title }),
                        Err(e) => serde_json::json!({ "error": e }),
                    };
                    invocation.return_value(Some(&(json.to_string(),).to_variant()));
                });
            }
            _ => invocation.return_dbus_error(
                "org.freedesktop.DBus.Error.UnknownMethod",
                &format!("no method {method}"),
            ),
        })
        .build()
}

/// `PIKKO_BROWSER_TEST_POSITION=lat,lon`: the rig has no location service,
/// so the pages' geolocation manager reports this place when a page the
/// person allowed asks.
pub fn mock_position(b: &Rc<Browser>) {
    let Some((lat, lon)) = std::env::var("PIKKO_BROWSER_TEST_POSITION")
        .ok()
        .and_then(|v| {
            let (a, o) = v.split_once(',')?;
            Some((a.trim().parse::<f64>().ok()?, o.trim().parse::<f64>().ok()?))
        })
    else {
        return;
    };
    let Some(manager) = b.pages_context().and_then(|c| c.geolocation_manager()) else {
        return;
    };
    manager.connect_start(move |m| {
        let m = m.clone();
        glib::idle_add_local_once(move || {
            let mut p = webkit6::GeolocationPosition::new(lat, lon, 10.0);
            m.update_position(&mut p);
        });
        true
    });
}

fn views(b: &Rc<Browser>) -> serde_json::Value {
    let chrome_ctx = b.chrome_views.borrow().context().clone();
    let page_ctx = b.pages_context();
    let mut out: Vec<(&str, WebView)> = vec![("chrome", b.chrome.clone())];
    if let Some(page) = b.page() {
        out.push(("page", page));
    }
    if let Some(p) = b.popover.view() {
        out.push(("popover", p));
    }
    let root = b.window.clone().upcast::<gtk4::Widget>();
    let list: Vec<serde_json::Value> = out
        .into_iter()
        .map(|(role, v)| {
            let ctx = v.web_context();
            let context = match ctx {
                Some(c) if c == chrome_ctx => "chrome",
                Some(c) if Some(&c) == page_ctx.as_ref() => "page",
                _ => "other",
            };
            let bounds = v.compute_bounds(&root);
            serde_json::json!({
                "role": role,
                "uri": v.uri().map(|u| u.to_string()),
                "context": context,
                "visible": v.is_visible() && v.is_mapped(),
                "scripts": WebViewExt::settings(&v).map(|s| s.enables_javascript_markup()),
                "x": bounds.map(|r| r.x()),
                "y": bounds.map(|r| r.y()),
                "w": bounds.map(|r| r.width()),
                "h": bounds.map(|r| r.height()),
            })
        })
        .collect();
    serde_json::Value::Array(list)
}
