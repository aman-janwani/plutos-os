//! pikko-web-host on a real WebKit view. GTK needs a display, so this runs
//! inside the rig after `rig_up` (desktop/docker/session-tests/t_noload.sh);
//! without WAYLAND_DISPLAY it says so and fails. `harness = false`: GTK
//! wants one thread, so the checks run in order from `main`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use futures_util::FutureExt;
use gtk4::prelude::*;
use gtk4::{gio, glib};
use pikko_bridge::{AgentCard, Event, IndicatorKind, IndicatorView, Surface, TextScale};
use pikko_web_host::scheme::{self, Asset, CSP};
use pikko_web_host::view::{self, Handler, ShellViews};
use pikko_web_host::{layer, stats};
use serde_json::{Value, json};
use webkit6::prelude::*;

const INDEX: &[u8] = b"<!doctype html><html><head><meta charset=\"utf-8\">\
<script defer src=\"index.js\"></script></head><body></body></html>";
// Records every event the host emits, as the page received it: the event's
// JSON text, which bridge.ts parses (WebKit's call-function arguments carry
// no booleans, arrays or null, so the event travels as one string).
const SCRIPT: &[u8] = b"window.__events = [];\
window.__pikko = { onEvent(e) { window.__events.push(typeof e === 'string' ? e : 'not a string'); } };";

// A page that shows another folder's page in a frame, as Office shows its
// editors.
const OUTER: &[u8] = b"<!doctype html><html><head><meta charset=\"utf-8\"></head>\
<body><iframe src=\"../inner/index.html\"></iframe></body></html>";
const INNER: &[u8] = b"<!doctype html><html><head><meta charset=\"utf-8\">\
<script defer src=\"index.js\"></script></head><body></body></html>";
const INNER_SCRIPT: &[u8] = b"window.__inner = window.parent !== window;";

static ASSETS: &[Asset] = &[
    ("testpage/index.html", INDEX, "text/html"),
    ("testpage/index.js", SCRIPT, "text/javascript"),
    ("outer/index.html", OUTER, "text/html"),
    ("inner/index.html", INNER, "text/html"),
    ("inner/index.js", INNER_SCRIPT, "text/javascript"),
];

fn wait_until(what: &str, secs: u64, cond: impl Fn() -> bool) {
    let ctx = glib::MainContext::default();
    let deadline = Instant::now() + Duration::from_secs(secs);
    // Wakes the loop so the deadline is checked even when nothing happens.
    let tick = glib::timeout_add_local(Duration::from_millis(20), || glib::ControlFlow::Continue);
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        ctx.iteration(true);
    }
    tick.remove();
}

fn load(view: &webkit6::WebView, uri: &str) {
    let done = Rc::new(Cell::new(false));
    let d = done.clone();
    let id = view.connect_load_changed(move |_, ev| {
        if ev == webkit6::LoadEvent::Finished {
            d.set(true);
        }
    });
    view.load_uri(uri);
    wait_until(uri, 30, || done.get());
    view.disconnect(id);
}

/// Runs `body` as an async JS function in the page, `m` bound to `arg`, and
/// returns its result as JSON.
fn js(view: &webkit6::WebView, body: &str, arg: &str) -> Value {
    let args = glib::VariantDict::new(None);
    args.insert_value("m", &arg.to_variant());
    let fut = view.call_async_javascript_function_future(body, Some(&args.end()), None, None);
    let v = glib::MainContext::default()
        .block_on(fut)
        .unwrap_or_else(|e| panic!("{body}: {e}"));
    serde_json::from_str(&v.to_json(0).map(|s| s.to_string()).unwrap_or_default())
        .unwrap_or(Value::Null)
}

/// Like [`js`], but fails instead of hanging if the page is blocked (a modal
/// dialog would block it).
fn js_within(view: &webkit6::WebView, secs: u64, body: &str) -> Value {
    let fut = view.call_async_javascript_function_future(body, None, None, None);
    let v = glib::MainContext::default()
        .block_on(glib::future_with_timeout(Duration::from_secs(secs), fut))
        .unwrap_or_else(|_| panic!("{body}: the page was blocked for {secs} s"))
        .unwrap_or_else(|e| panic!("{body}: {e}"));
    serde_json::from_str(&v.to_json(0).map(|s| s.to_string()).unwrap_or_default())
        .unwrap_or(Value::Null)
}

fn toplevels() -> u32 {
    gtk4::Window::toplevels().n_items()
}

fn post(view: &webkit6::WebView, message: &str) -> Value {
    js(
        view,
        "return await window.webkit.messageHandlers.pikko.postMessage(m);",
        message,
    )
}

/// The policy the page got: WebKit doesn't expose a custom scheme's
/// response headers, so the page provokes a violation (a fetch) and reports
/// the policy text the `securitypolicyviolation` event carries.
fn csp(view: &webkit6::WebView) -> Option<String> {
    let v = js(
        view,
        "return await new Promise(resolve => {
           // Only the probe's own violation: a 404 page can also report an
           // unrelated one (an inline style) first.
           document.addEventListener('securitypolicyviolation', e => {
             if (String(e.blockedURI).startsWith('https://example.com'))
               resolve(e.originalPolicy + ' | ' + e.effectiveDirective);
           });
           fetch('https://example.com/').catch(() => {});
           setTimeout(() => resolve(null), 3000);
         });",
        "",
    );
    v.as_str().map(str::to_owned)
}

const VIOLATION: &str = "default-src pikko:; connect-src 'none' | connect-src";

fn status(view: &webkit6::WebView) -> u32 {
    view.main_resource()
        .and_then(|r| r.response())
        .map(|r| r.status_code())
        .unwrap_or(0)
}

fn window_with(app_view: &webkit6::WebView) -> gtk4::Window {
    let win = gtk4::Window::new();
    win.set_default_size(320, 200);
    win.set_child(Some(app_view));
    win.present();
    win
}

fn main() {
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        eprintln!("webkit test: no WAYLAND_DISPLAY; run it inside the rig after rig_up");
        std::process::exit(1);
    }
    // --- no inspector server from the environment (release rule) -------
    // SAFETY: single-threaded here, before GTK or WebKit start.
    unsafe {
        std::env::set_var("WEBKIT_INSPECTOR_SERVER", "127.0.0.1:9222");
        std::env::set_var("WEBKIT_INSPECTOR_HTTP_SERVER", "127.0.0.1:9223");
    }
    // A host that forgot to scrub gets no web views at all (the check comes
    // before anything WebKit, so this is safe before gtk::init).
    if !cfg!(feature = "test-hooks") {
        assert!(
            matches!(
                ShellViews::new(),
                Err(view::InspectorEnabled("WEBKIT_INSPECTOR_SERVER"))
            ),
            "ShellViews::new refuses to start with the inspector enabled"
        );
    }
    // SAFETY: as above.
    unsafe {
        view::scrub_inspector_env();
    }
    let kept = cfg!(feature = "test-hooks");
    assert_eq!(std::env::var_os("WEBKIT_INSPECTOR_SERVER").is_some(), kept);
    assert_eq!(
        std::env::var_os("WEBKIT_INSPECTOR_HTTP_SERVER").is_some(),
        kept
    );
    // SAFETY: as above.
    unsafe {
        std::env::remove_var("WEBKIT_INSPECTOR_SERVER");
        std::env::remove_var("WEBKIT_INSPECTOR_HTTP_SERVER");
    }
    println!("ok inspector env");

    gtk4::init().expect("gtk init");

    let mut views = ShellViews::new().expect("no inspector variables are set");
    let dynamic_hits = Rc::new(RefCell::new(Vec::<String>::new()));
    let hits = dynamic_hits.clone();
    scheme::register(
        views.context(),
        ASSETS,
        Rc::new(move |key: &str| {
            hits.borrow_mut().push(key.to_owned());
            (key == "testpage/dynamic.txt")
                .then(|| (glib::Bytes::from_static(b"hello"), "text/plain".to_owned()))
        }),
    );

    // --- settings: what every view gets -------------------------------
    let view_a = views.create(Surface::TestPage);
    let _win_a = window_with(&view_a);
    let s = WebViewExt::settings(&view_a).expect("settings");
    assert!(!s.enables_webgl(), "WebGL off");
    assert!(!s.enables_media(), "media off");
    assert!(!s.enables_page_cache(), "page cache off");
    assert!(!s.enables_html5_local_storage(), "local storage off");
    assert!(!s.enables_html5_database(), "HTML5 database off");
    assert_eq!(
        s.enables_developer_extras(),
        cfg!(all(debug_assertions, feature = "test-hooks")),
        "developer tools only in debug test-hooks builds"
    );
    assert!(
        !s.is_javascript_can_open_windows_automatically(),
        "no pop-ups"
    );
    let ctx = views.context();
    assert_eq!(ctx.cache_model(), webkit6::CacheModel::DocumentViewer);
    let session = view_a.network_session().expect("network session");
    assert!(session.is_ephemeral(), "the network session is ephemeral");
    println!("ok settings");

    // --- scheme: headers and 404s ---------------------------------------
    load(&view_a, "pikko://shell/testpage/index.html");
    assert_eq!(status(&view_a), 200);
    assert_eq!(CSP, "default-src pikko:; connect-src 'none'");
    assert_eq!(
        csp(&view_a).as_deref(),
        Some(VIOLATION),
        "the page runs under the CSP header"
    );
    load(&view_a, "pikko://shell/testpage/");
    assert_eq!(
        status(&view_a),
        200,
        "a surface folder serves its index.html"
    );
    load(&view_a, "pikko://shell/testpage/dynamic.txt");
    assert_eq!(
        status(&view_a),
        200,
        "the dynamic callback serves what assets lack"
    );
    assert_eq!(csp(&view_a).as_deref(), Some(VIOLATION));
    for uri in [
        "pikko://shell/testpage/missing.js",
        "pikko://shell/testpage/%2e%2e/testpage/missing.js",
    ] {
        load(&view_a, uri);
        assert_eq!(status(&view_a), 404, "{uri}");
        assert_eq!(csp(&view_a).as_deref(), Some(VIOLATION), "{uri} too");
    }
    assert!(
        !dynamic_hits.borrow().iter().any(|k| k.contains("..")),
        "no traversal reaches the dynamic callback: {:?}",
        dynamic_hits.borrow()
    );
    // Another surface's folder is served to that surface's own view only.
    let view_d = views.create(Surface::Dock);
    let _win_d = window_with(&view_d);
    load(&view_d, "pikko://shell/dock/index.html");
    assert_eq!(status(&view_d), 404, "no dock assets in this test");
    assert_eq!(csp(&view_d).as_deref(), Some(VIOLATION));
    println!("ok scheme");

    // --- navigation policy ---------------------------------------------
    load(&view_a, "pikko://shell/testpage/index.html");
    let before = stats::snapshot().refused_loads.len();
    view_a.load_uri("http://10.0.2.2/");
    wait_until("refused http load", 10, || {
        stats::snapshot().refused_loads.len() > before
    });
    assert_eq!(
        stats::snapshot().refused_loads.last().map(String::as_str),
        Some("http://10.0.2.2/")
    );
    view_a.load_uri("data:text/html,<p>x</p>");
    wait_until("refused data: load", 10, || {
        stats::snapshot().refused_loads.len() > before + 1
    });
    // Another pikko:// host is off pikko://shell/ too.
    view_a.load_uri("pikko://other/testpage/index.html");
    wait_until("refused pikko://other load", 10, || {
        stats::snapshot().refused_loads.len() > before + 2
    });
    // file:// loaded by the host reaches the policy and is refused.
    view_a.load_uri("file:///etc/passwd");
    wait_until("refused file:// load", 10, || {
        stats::snapshot()
            .refused_loads
            .iter()
            .any(|u| u == "file:///etc/passwd")
    });
    // file:// asked for by the page never even reaches the policy: WebKit
    // refuses it first ("Not allowed to load local resource", pikko is not
    // a local scheme). Either way the view stays on its page.
    let refused = stats::snapshot().refused_loads.len();
    js(
        &view_a,
        "location.href = 'file:///etc/hostname'; return 1;",
        "",
    );
    js(
        &view_a,
        "location.href = 'http://10.0.2.2/from-page'; return 1;",
        "",
    );
    wait_until("refused http navigation from the page", 10, || {
        stats::snapshot().refused_loads.len() > refused
    });
    assert_eq!(
        stats::snapshot().refused_loads.last().map(String::as_str),
        Some("http://10.0.2.2/from-page")
    );
    assert_eq!(
        view_a.uri().as_deref(),
        Some("pikko://shell/testpage/index.html"),
        "the page's file:// navigation never happened"
    );
    assert!(
        !stats::snapshot()
            .refused_loads
            .iter()
            .any(|u| u == "file:///etc/hostname"),
        "WebKit refuses a page's file:// navigation before the policy"
    );
    assert_eq!(
        view_a.uri().as_deref(),
        Some("pikko://shell/testpage/index.html"),
        "the view stays on its page"
    );
    // Navigation stays inside the view's own surface folder.
    let refused = stats::snapshot().refused_loads.len();
    view_a.load_uri("pikko://shell/dock/index.html");
    wait_until("refused other-surface load", 10, || {
        stats::snapshot().refused_loads.len() > refused
    });
    js(
        &view_a,
        "location.href = 'pikko://shell/control/'; return 1;",
        "",
    );
    wait_until("refused other-surface navigation from the page", 10, || {
        stats::snapshot().refused_loads.len() > refused + 1
    });
    // A climb out of the folder is normalised by WebKit, then refused.
    view_a.load_uri("pikko://shell/testpage/%2e%2e/%2e%2e/%2e%2e/etc/passwd");
    wait_until("refused climb out of the folder", 10, || {
        stats::snapshot().refused_loads.len() > refused + 2
    });
    let log = stats::snapshot().refused_loads;
    assert_eq!(
        log[log.len() - 3..],
        [
            "pikko://shell/dock/index.html",
            "pikko://shell/control/",
            "pikko://shell/etc/passwd"
        ]
    );
    assert_eq!(
        view_a.uri().as_deref(),
        Some("pikko://shell/testpage/index.html")
    );
    println!("ok policy");

    // --- frames: only the folders the view was given -------------------
    let inner_runs = |v: &webkit6::WebView| {
        js(
            v,
            "const w = document.querySelector('iframe').contentWindow;
             try { return w.__inner === true; } catch (e) { return false; }",
            "",
        ) == json!(true)
    };
    let inner = "pikko://shell/inner/index.html";
    let refusals = |uri: &str| {
        let log = stats::snapshot().refused_loads;
        log.iter().filter(|u| *u == uri).count()
    };
    // Given no frame folder, another folder's page doesn't load in a frame.
    let closed = views.create_in("pikko://shell/outer/".to_owned());
    let _win_closed = window_with(&closed);
    load(&closed, "pikko://shell/outer/index.html");
    wait_until("the refused frame", 10, || refusals(inner) == 1);
    assert!(!inner_runs(&closed), "no frame outside the view's folder");
    // Given the folder, it does.
    let framed = views.create_with_frames(
        "pikko://shell/outer/".to_owned(),
        vec!["pikko://shell/inner/".to_owned()],
    );
    let _win_framed = window_with(&framed);
    load(&framed, "pikko://shell/outer/index.html");
    wait_until("the frame's page to run", 10, || inner_runs(&framed));
    assert_eq!(refusals(inner), 1, "the allowed frame is not refused");
    // The folder is for frames only: the view itself never goes there, and a
    // frame goes nowhere else.
    framed.load_uri(inner);
    wait_until("refused frame folder in the view itself", 10, || {
        refusals(inner) == 2
    });
    assert_eq!(
        framed.uri().as_deref(),
        Some("pikko://shell/outer/index.html"),
        "the view stays on its page"
    );
    assert!(inner_runs(&framed), "and its frame is still there");
    for uri in ["pikko://shell/testpage/index.html", "http://10.0.2.2/frame"] {
        let before = refusals(uri);
        js(
            &framed,
            "document.querySelector('iframe').src = m; return 1;",
            uri,
        );
        wait_until("refused frame navigation", 10, || refusals(uri) > before);
    }
    println!("ok frames");

    // --- no downloads ------------------------------------------------------
    let started = Rc::new(Cell::new(0u32));
    let finished = Rc::new(Cell::new(false));
    let (st, fi) = (started.clone(), finished.clone());
    views
        .network_session()
        .connect_download_started(move |_, dl| {
            st.set(st.get() + 1);
            let fi = fi.clone();
            dl.connect_finished(move |d| {
                // A cancelled download also emits finished, after failed; only a
                // completed one has a destination.
                if d.destination().is_some() {
                    fi.set(true);
                }
            });
        });
    js(
        &view_a,
        "const a = document.createElement('a'); a.href = 'index.js'; a.download = 'x.js';
         document.body.append(a); a.click(); return 1;",
        "",
    );
    wait_until("the download is refused", 10, || {
        stats::snapshot()
            .refused_loads
            .last()
            .is_some_and(|u| u == "download pikko://shell/testpage/index.js")
    });
    // WebKit can't download pikko:// at all ("The URL can't be shown"), and
    // every other scheme is refused before a page gets that far, so the
    // cancel itself is checked on a download WebKit would complete: a data:
    // URI asked for directly on the session.
    views
        .network_session()
        .download_uri("data:text/plain,hello");
    wait_until("the data: download is refused", 10, || {
        stats::snapshot()
            .refused_loads
            .last()
            .is_some_and(|u| u == "download data:text/plain,hello")
    });
    let spin = Instant::now() + Duration::from_secs(2);
    wait_until("two seconds", 5, || Instant::now() > spin);
    assert_eq!(started.get(), 2, "WebKit started two downloads");
    assert!(!finished.get(), "and neither completed");
    println!("ok downloads");

    // --- no browser UI: dialogs, print, fullscreen, file chooser -----------
    let windows = toplevels();
    let r = js_within(
        &view_a,
        5,
        "alert('x'); const c = confirm('y'); const p = prompt('z', 'default');
         return [c, p];",
    );
    assert_eq!(
        r,
        json!([false, null]),
        "dialogs answer at once, as cancelled"
    );
    js_within(&view_a, 5, "window.print(); return 1;");
    let r = js_within(
        &view_a,
        5,
        "try { await document.documentElement.requestFullscreen(); return 'full'; }
         catch (e) { return document.fullscreenElement === null ? 'refused' : 'odd'; }",
    );
    assert_eq!(r, json!("refused"));
    js_within(
        &view_a,
        5,
        "const i = document.createElement('input'); i.type = 'file';
         document.body.append(i); i.click(); return 1;",
    );
    let spin = Instant::now() + Duration::from_millis(500);
    wait_until("half a second", 5, || Instant::now() > spin);
    assert_eq!(
        toplevels(),
        windows,
        "no dialog, print or chooser window opened"
    );
    let s = WebViewExt::settings(&view_a).expect("settings");
    assert!(!s.enables_fullscreen(), "fullscreen off");
    println!("ok browser ui");

    // --- bridge ----------------------------------------------------------
    let seen = Rc::new(RefCell::new(Vec::new()));
    let s2 = seen.clone();
    let handler: Handler = Rc::new(move |env: pikko_bridge::Envelope| {
        s2.borrow_mut().push(env.clone());
        async move { Ok(json!({"echo": env.id})) }.boxed_local()
    });
    view::bridge_attach(&view_a, Surface::TestPage, handler);
    load(&view_a, "pikko://shell/testpage/index.html");
    let r = post(&view_a, r#"{"id":5,"body":{"call":"surface_ready"}}"#);
    assert_eq!(r, json!({"id": 5, "ok": {"echo": 5}, "err": null}));
    assert_eq!(seen.borrow().len(), 1);

    let errors = stats::snapshot().bridge_errors;
    let r = post(&view_a, r#"{"id":6,"body":{"call":"surface_ready"},"x":1}"#);
    assert_eq!(r["ok"], Value::Null);
    assert_eq!(r["err"], json!("malformed message"));
    assert_eq!(r["id"], json!(6), "the id is echoed when it can be read");
    let r = post(&view_a, r#"{"id":7,"body":{"call":"agent_tiers"}}"#);
    assert_eq!(
        r["err"],
        json!("not allowed: agent"),
        "permissions follow the view's surface"
    );
    let big = format!(
        r#"{{"id":8,"body":{{"call":"agent_ask","args":{{"text":"{}"}}}}}}"#,
        "a".repeat(70_000)
    );
    let r = post(&view_a, &big);
    assert_eq!(r["err"], json!("message too big"));
    let r = js(
        &view_a,
        "return await window.webkit.messageHandlers.pikko.postMessage({id: 9});",
        "",
    );
    assert_eq!(
        r["err"],
        json!("malformed message"),
        "only strings are messages"
    );
    assert_eq!(stats::snapshot().bridge_errors, errors + 4);
    assert_eq!(
        seen.borrow().len(),
        1,
        "refused messages never reach the handler"
    );

    // The same path without a view (CallAs).
    let h2: Handler = Rc::new(|_| async { Err("nope".to_owned()) }.boxed_local());
    let reply = glib::MainContext::default().block_on(view::dispatch(
        Surface::Dock,
        r#"{"id":3,"body":{"call":"agent_tiers"}}"#,
        &h2,
    ));
    assert_eq!(reply, pikko_bridge::Reply::err(3, "nope"));
    println!("ok bridge");

    // --- events: arguments as data; nulls, booleans and numbers intact ----
    let events = [
        Event::Indicator {
            state: IndicatorView::of(IndicatorKind::Device),
        },
        Event::AgentCard(AgentCard::Working { place: None }),
        Event::AgentCard(AgentCard::Done {
            message: "</script><img src=x onerror=alert(1)> \"quoted\" \u{202e}".into(),
            place: None,
            change_id: None,
        }),
        Event::A11y {
            high_contrast: true,
            reduce_motion: false,
            text_scale: TextScale::new(1.25),
        },
    ];
    for ev in &events {
        view::emit(&view_a, ev);
    }
    wait_until("events delivered", 10, || {
        js(&view_a, "return window.__events.length;", "") == json!(events.len())
    });
    let got = js(&view_a, "return window.__events;", "");
    for (i, ev) in events.iter().enumerate() {
        let sent = serde_json::to_value(ev).unwrap();
        let received: Value = serde_json::from_str(got[i].as_str().unwrap()).unwrap();
        assert_eq!(received, sent, "event {i} arrives as the same data");
    }
    println!("ok emit");

    // --- one web process for related views ---------------------------------
    let view_b = views.create(Surface::TestPage);
    let _win_b = window_with(&view_b);
    load(&view_b, "pikko://shell/testpage/index.html");
    assert_eq!(
        view_b.context().as_ref(),
        Some(views.context()),
        "same context"
    );
    assert_eq!(
        view_b.network_session().as_ref(),
        Some(&session),
        "same network session"
    );
    // That both share one web process is checked on the shell (t_skeleton).
    println!("ok related");

    // --- never zoomed -----------------------------------------------------
    // WebKit scales page zoom by GTK's font DPI; unset, views after the
    // first came up at zoom NaN and drew nothing. ShellViews gives GTK one.
    let dpi = gtk4::Settings::default()
        .map(|s| s.gtk_xft_dpi())
        .unwrap_or(0);
    assert!(dpi > 0, "GTK has a font DPI ({dpi})");
    for v in [&view_a, &view_b] {
        assert_eq!(v.zoom_level(), 1.0, "a view, first or not, is unzoomed");
    }
    println!("ok zoom");

    // --- layer surfaces --------------------------------------------------
    let app = gtk4::Application::builder()
        .application_id("org.pikkoos.WebHostTest")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).expect("register");
    let monitor = gtk4::gdk::Display::default()
        .and_then(|d| d.monitors().item(0))
        .and_then(|m| m.downcast::<gtk4::gdk::Monitor>().ok())
        .expect("a monitor");
    let spec = layer::LayerSpec {
        layer: gtk4_layer_shell::Layer::Top,
        anchors: layer::Edges {
            top: true,
            left: true,
            ..layer::Edges::NONE
        },
        exclusive: 0,
        keyboard: gtk4_layer_shell::KeyboardMode::None,
        monitor: Some(monitor.clone()),
        namespace: "pikko-webhost-test",
    };
    let win = layer::layer_window(&app, &spec);
    win.set_default_size(100, 50);
    win.present();
    wait_until("layer window mapped", 10, || win.is_mapped());
    let kept = layer::layer_spec(&win).expect("the window keeps its LayerSpec");
    assert_eq!(kept.namespace, "pikko-webhost-test");
    assert_eq!(kept.anchors, spec.anchors);
    assert_eq!(layer::layer_monitor(&win).as_ref(), Some(&monitor));
    layer::set_input_rects(
        &win,
        &[pikko_bridge::Rect {
            x: 0,
            y: 0,
            width: 10,
            height: 10,
        }],
    );
    assert_eq!(
        layer::input_rects(&win).len(),
        1,
        "the input rects are kept"
    );
    println!("ok layer");

    println!("WEBKIT TESTS PASSED");
}
