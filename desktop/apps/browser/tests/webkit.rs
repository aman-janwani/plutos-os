//! Plutos Browser's page views on real WebKit. GTK needs a display, so this
//! runs inside the rig after `rig_up` (desktop/docker/cc-tests/t_browser_window.sh,
//! desktop/docker/rig/cargo-tests.sh); without WAYLAND_DISPLAY it says so and
//! fails. `harness = false`: GTK wants one thread, so the checks run in order
//! from `main`, as pikko-web-host's own WebKit test does.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::glib;
use gtk4::prelude::*;
use pikko_browser::views::{PageViews, web_settings};
use pikko_browser_core::Profile;
use pikko_web_host::scheme::{self, Asset, CSP};
use pikko_web_host::view::ShellViews;
use serde_json::Value;
use webkit6::prelude::*;

const MARKER: &str = "PLUTOS-CHROME-ONLY";
const CHROME: &[u8] = b"<!doctype html><html><head><meta charset=\"utf-8\"></head>\
<body>PLUTOS-CHROME-ONLY</body></html>";
static ASSETS: &[Asset] = &[("browser/index.html", CHROME, "text/html")];

fn wait_until(what: &str, secs: u64, cond: impl Fn() -> bool) {
    let ctx = glib::MainContext::default();
    let deadline = Instant::now() + Duration::from_secs(secs);
    let tick = glib::timeout_add_local(Duration::from_millis(20), || glib::ControlFlow::Continue);
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        ctx.iteration(true);
    }
    tick.remove();
}

/// Runs the loop for `ms` milliseconds.
fn settle(ms: u64) {
    let until = Instant::now() + Duration::from_millis(ms);
    wait_until("nothing", 30, || Instant::now() >= until);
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

/// Runs `body` as an async function in the page's own world (a test reads
/// what the page itself could do) and returns its result as JSON.
fn js(view: &webkit6::WebView, body: &str) -> Value {
    let fut = view.call_async_javascript_function_future(body, None, None, None);
    let v = glib::MainContext::default()
        .block_on(glib::future_with_timeout(Duration::from_secs(15), fut))
        .unwrap_or_else(|_| panic!("{body}: the page was blocked"))
        .unwrap_or_else(|e| panic!("{body}: {e}"));
    serde_json::from_str(&v.to_json(0).map(|s| s.to_string()).unwrap_or_default())
        .unwrap_or(Value::Null)
}

fn window_with(view: &webkit6::WebView) -> gtk4::Window {
    let win = gtk4::Window::new();
    win.set_default_size(480, 320);
    win.set_child(Some(view));
    win.present();
    win
}

fn scratch() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pikko-browser-webkit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch folder");
    dir
}

fn main() {
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        eprintln!("pikko-browser webkit test: needs a display (run it in the rig after rig_up)");
        std::process::exit(1);
    }
    gtk4::init().expect("GTK starts");
    let tmp = scratch();
    let profile = Profile {
        data: tmp.join("data"),
        cache: tmp.join("cache"),
    };

    // The chrome's views, as the browser makes them: pikko-web-host's one
    // context and ephemeral session, with the pikko:// scheme.
    let mut chrome = ShellViews::new().expect("chrome views");
    let dynamic: scheme::Dynamic = Rc::new(|_| None);
    scheme::register_with_csp(chrome.context(), ASSETS, dynamic, CSP);
    let chrome_view = chrome.create_in(scheme::app_prefix("browser"));
    let _chrome_win = window_with(&chrome_view);
    load(&chrome_view, "pikko://app/browser/index.html");
    assert_eq!(
        js(&chrome_view, "return document.body.innerText.trim();"),
        Value::from(MARKER),
        "the chrome's own page loads in the chrome"
    );

    let pages = PageViews::new(&profile);
    let page = pages.create();
    let _page_win = window_with(&page);

    // --- pages_never_share_the_chrome_context -----------------------------
    assert_ne!(pages.context(), chrome.context(), "a context of its own");
    assert_ne!(
        pages.network_session(),
        chrome.network_session(),
        "a network session of its own"
    );
    assert_eq!(page.context().as_ref(), Some(pages.context()));
    assert_eq!(
        page.network_session().as_ref(),
        Some(pages.network_session())
    );
    assert_ne!(page.context(), chrome_view.context());
    assert_ne!(page.network_session(), chrome_view.network_session());
    // Lasting (cookies and sign-ins survive a restart), in the profile's folders.
    assert!(!pages.network_session().is_ephemeral());
    assert_eq!(
        pages.network_session().tls_errors_policy(),
        webkit6::TLSErrorsPolicy::Fail,
        "certificate errors are never ignored"
    );
    // A second tab shares the pages' context and session, never the chrome's.
    let page2 = pages.create();
    assert_eq!(page2.context().as_ref(), Some(pages.context()));
    assert_eq!(
        page2.network_session().as_ref(),
        Some(pages.network_session())
    );
    drop(page2);
    println!("ok pages_never_share_the_chrome_context");

    // --- page_cannot_load_pikko_scheme -------------------------------------
    load(&page, "about:blank");
    let committed: Rc<RefCell<Vec<String>>> = Rc::default();
    let c = committed.clone();
    let id_changed = page.connect_load_changed(move |v, ev| {
        if ev == webkit6::LoadEvent::Committed {
            c.borrow_mut()
                .push(v.uri().map(|u| u.to_string()).unwrap_or_default());
        }
    });
    page.load_uri("pikko://app/browser/index.html");
    settle(3_000);
    assert!(
        committed.borrow().iter().all(|u| !u.starts_with("pikko:")),
        "no pikko:// page ever committed in a page view: {:?}",
        committed.borrow()
    );
    let body = js(
        &page,
        "return document.documentElement ? document.documentElement.innerText : '';",
    );
    assert!(
        !body.as_str().unwrap_or_default().contains(MARKER),
        "the chrome's page never shows in a page view: {body}"
    );
    page.disconnect(id_changed);
    println!("ok page_cannot_load_pikko_scheme");

    // --- inspector_and_automation_off -------------------------------------
    let s = WebViewExt::settings(&page).expect("the page view's settings");
    assert_eq!(
        s.enables_developer_extras(),
        cfg!(feature = "test-hooks"),
        "the inspector exists only in test-hooks builds"
    );
    assert!(!pages.context().is_automation_allowed(), "no WebDriver");
    assert!(!page.is_controlled_by_automation());
    assert!(s.enables_javascript());
    assert!(!s.allows_file_access_from_file_urls());
    assert!(!s.allows_universal_access_from_file_urls());
    assert!(!s.is_javascript_can_open_windows_automatically());
    assert!(
        s.enables_site_specific_quirks(),
        "site quirks are on for pages"
    );
    assert!(s.enables_webgl());
    // The same settings, fresh.
    let fresh = web_settings();
    assert_eq!(
        fresh.enables_developer_extras(),
        s.enables_developer_extras()
    );
    println!("ok inspector_and_automation_off");

    // --- file_page_cannot_read_other_files ---------------------------------
    let files = tmp.join("files");
    std::fs::create_dir_all(&files).unwrap();
    std::fs::write(files.join("secret.txt"), "PLUTOS-SECRET").unwrap();
    std::fs::write(
        files.join("page.html"),
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>file page</title></head><body>a file page</body></html>",
    )
    .unwrap();
    let page_uri = format!("file://{}", files.join("page.html").display());
    load(&page, &page_uri);
    assert_eq!(
        js(&page, "return document.title;"),
        Value::from("file page")
    );
    let got = js(
        &page,
        "const tries = [];
         try { const r = await fetch('secret.txt'); tries.push(await r.text()); } catch (e) { tries.push('blocked'); }
         tries.push(await new Promise(done => {
           const x = new XMLHttpRequest();
           x.onload = () => done(x.responseText);
           x.onerror = () => done('blocked');
           try { x.open('GET', 'secret.txt'); x.send(); } catch (e) { done('blocked'); }
         }));
         tries.push(await new Promise(done => {
           const f = document.createElement('iframe');
           f.src = 'secret.txt';
           f.onload = () => { try { done(f.contentDocument ? f.contentDocument.body.innerText : 'blocked'); } catch (e) { done('blocked'); } };
           document.body.appendChild(f);
           setTimeout(() => done('blocked'), 3000);
         }));
         return tries;",
    );
    let tries = got.as_array().cloned().unwrap_or_default();
    assert_eq!(tries.len(), 3, "{got}");
    for t in &tries {
        assert!(
            !t.as_str().unwrap_or_default().contains("PLUTOS-SECRET"),
            "a file page read another file: {got}"
        );
    }
    println!("ok file_page_cannot_read_other_files");

    // --- top_level_data_and_blob_refused (a frame may still show data:) ----
    std::fs::write(
        files.join("nav.html"),
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>nav</title></head><body>\
<iframe id=\"f\" onload=\"window.__framed = 1\" src=\"data:text/html,<p>inside</p>\"></iframe></body></html>",
    )
    .unwrap();
    let nav_uri = format!("file://{}", files.join("nav.html").display());
    load(&page, &nav_uri);
    wait_until("the data: frame", 10, || {
        js(&page, "return window.__framed === 1;") == Value::Bool(true)
    });
    for (what, script) in [
        (
            "data",
            "location.href = 'data:text/html,<title>phish</title>'; return 1;",
        ),
        (
            "blob",
            "const b = new Blob(['<title>phish</title>'], { type: 'text/html' });
             location.href = URL.createObjectURL(b); return 1;",
        ),
    ] {
        js(&page, script);
        settle(2_000);
        let uri = page.uri().map(|u| u.to_string()).unwrap_or_default();
        assert_eq!(
            uri, nav_uri,
            "a page can't open a {what}: address at the top"
        );
        assert_eq!(
            js(&page, "return document.title;"),
            Value::from("nav"),
            "{what}: the page stayed"
        );
    }
    println!("ok top_level_data_and_blob_refused");

    // --- user_agent_is_webkits_own -----------------------------------------
    let ua = s.user_agent().map(|u| u.to_string()).unwrap_or_default();
    assert!(!ua.is_empty());
    assert_eq!(
        Some(ua.clone()),
        webkit6::Settings::new().user_agent().map(|u| u.to_string()),
        "the user agent is WebKit's own"
    );
    for word in ["Plutos", "Pikko", "plutos", "pikko"] {
        assert!(!ua.contains(word), "{word} in {ua}");
    }
    let page_ua = js(&page, "return navigator.userAgent;");
    assert_eq!(page_ua, Value::from(ua));
    println!("ok user_agent_is_webkits_own");

    let _ = std::fs::remove_dir_all(&tmp);
    println!("BROWSER WEBKIT TESTS PASSED");
}
