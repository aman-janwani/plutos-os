//! The page views: one WebKit context and one lasting network session for
//! every tab, never the chrome's. No `pikko://` scheme is registered here,
//! so no page can load the chrome or another Plutos page.
//!
//! Task 45e: a private window's pages ([`PageViews::private`]) have a context
//! and a throwaway session of their own; every page's content manager gets
//! the tracker list, and every session tracking prevention.

use std::path::Path;

use gtk4::{gio, glib};
use pikko_browser_core::Profile;
use pikko_web_host::view::acceleration_policy;
use webkit6::prelude::*;
use webkit6::{
    CacheModel, CookiePersistentStorage, NavigationPolicyDecision, NetworkSession,
    PolicyDecisionType, Settings, TLSErrorsPolicy, UserContentManager, WebContext, WebView,
};

use crate::{filters, sleep};

/// Schemes a page view may navigate to. Anything else (`pikko:`, a program's
/// own scheme) is refused before it loads.
const PAGE_SCHEMES: [&str; 6] = ["http", "https", "file", "about", "data", "blob"];

/// The lasting session's cookies, in the profile's folder (only the person may
/// read it, [`private_dir`]).
const COOKIES: &str = "cookies.sqlite";

/// The pages' context and lasting session. Every tab's view comes from here.
pub struct PageViews {
    context: WebContext,
    session: NetworkSession,
    private: bool,
}

impl PageViews {
    /// A context of its own (never pikko-web-host's) with automation off,
    /// and a lasting session in `profile`'s folders that fails every load
    /// with a certificate error.
    pub fn new(profile: &Profile) -> PageViews {
        let context = page_context();
        let session = match (private_dir(&profile.data), private_dir(&profile.cache)) {
            (Some(data), Some(cache)) => {
                let session = NetworkSession::new(Some(data), Some(cache));
                // A lasting session keeps page storage in its folder, but
                // cookies only in memory until it is told a file: without
                // this every sign-in is gone when the window closes.
                if let (Some(cookies), Some(file)) = (
                    session.cookie_manager(),
                    profile.data.join(COOKIES).to_str(),
                ) {
                    cookies.set_persistent_storage(file, CookiePersistentStorage::Sqlite);
                }
                session
            }
            _ => {
                glib::g_warning!(
                    "pikko-browser",
                    "the profile's folders can't be used; nothing will be kept"
                );
                NetworkSession::new_ephemeral()
            }
        };
        session.set_tls_errors_policy(TLSErrorsPolicy::Fail);
        // Test hooks only: the rig's own certificate, for one host.
        if let Some((host, cert)) = test_trust() {
            match gio::TlsCertificate::from_file(&cert) {
                Ok(c) => session.allow_tls_certificate_for_host(&c, &host),
                Err(e) => glib::g_warning!("pikko-browser", "test certificate not read: {e}"),
            }
        }
        // Test hooks only: the rig counts what the page session sends
        // (t_browser_tabs.sh, suggestions_never_leave_the_computer).
        #[cfg(feature = "test-hooks")]
        if let Ok(proxy) = std::env::var("PIKKO_BROWSER_TEST_PROXY") {
            let settings = webkit6::NetworkProxySettings::new(Some(&proxy), &[]);
            session.set_proxy_settings(webkit6::NetworkProxyMode::Custom, Some(&settings));
        }
        // Downloads: each window follows its session's (downloads.rs).
        filters::enable_itp(&session, "lasting");
        PageViews {
            context,
            session,
            private: false,
        }
    }

    /// A private window's pages (Task 45e): a context of their own and a
    /// throwaway session, so nothing is written to disk and nothing is
    /// shared with any other window, private or not. Tracking prevention is
    /// on here too; it keeps what it learns in memory only.
    pub fn private() -> PageViews {
        let context = page_context();
        let session = NetworkSession::new_ephemeral();
        session.set_tls_errors_policy(TLSErrorsPolicy::Fail);
        if let Some((host, cert)) = test_trust() {
            match gio::TlsCertificate::from_file(&cert) {
                Ok(c) => session.allow_tls_certificate_for_host(&c, &host),
                Err(e) => glib::g_warning!("pikko-browser", "test certificate not read: {e}"),
            }
        }
        filters::enable_itp(&session, "private");
        PageViews {
            context,
            session,
            private: true,
        }
    }

    /// Whether these are a private window's pages: their history, session
    /// file, downloads list, bookmarks suggestions and saved passwords stay
    /// off (Tasks 45c, 45d and 45i check this before they record anything).
    pub fn is_private(&self) -> bool {
        self.private
    }

    pub fn context(&self) -> &WebContext {
        &self.context
    }

    pub fn network_session(&self) -> &NetworkSession {
        &self.session
    }

    /// The view for a page a tab's page opened (a link with a target): it
    /// shares the opener's web process, context and session, as WebKit
    /// requires for `window.opener`, and gets the same page rules.
    pub fn create_related(&self, opener: &WebView) -> WebView {
        let manager = UserContentManager::new();
        filters::attach(&manager);
        let view = WebView::builder()
            .related_view(opener)
            .user_content_manager(&manager)
            .settings(&web_settings())
            .build();
        page_rules(&view);
        view
    }

    /// A new tab's view: the pages' context and session, [`web_settings`],
    /// a content manager of its own, and the page rules. Nothing is loaded.
    pub fn create(&self) -> WebView {
        // The tracker list on every page's content manager (load nothing
        // before `filters::when_ready`).
        let manager = UserContentManager::new();
        filters::attach(&manager);
        let view = WebView::builder()
            .web_context(&self.context)
            .network_session(&self.session)
            .user_content_manager(&manager)
            .settings(&web_settings())
            .build();
        page_rules(&view);
        view
    }
}

/// The pages' context: Task 45f's memory limit for each web process and our
/// web process extension (`pikko-browser-pages`, which reports each page's
/// memory), both of which WebKit takes only when the context is made; then
/// automation off and a browser's cache model. Test hooks may name another
/// extensions folder (`PIKKO_BROWSER_TEST_EXTENSIONS`).
fn page_context() -> WebContext {
    let dir = std::env::var_os("PIKKO_BROWSER_TEST_EXTENSIONS")
        .filter(|_| cfg!(feature = "test-hooks"))
        .map_or_else(
            || std::path::PathBuf::from(sleep::EXTENSIONS_DIR),
            Into::into,
        );
    let context = sleep::page_context(&dir);
    context.set_automation_allowed(false);
    context.set_cache_model(CacheModel::WebBrowser);
    context
}

/// `dir` made (only the person may read it) and as a string, or `None` when
/// it can't be used.
fn private_dir(dir: &Path) -> Option<&str> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .ok()?;
    dir.to_str()
}

/// The settings every page view gets. The user agent is WebKit's own, so a
/// site sees the browser it is talking to.
pub fn web_settings() -> Settings {
    let s = Settings::new();
    s.set_enable_javascript(true);
    // The inspector exists only in test-hooks builds.
    s.set_enable_developer_extras(cfg!(feature = "test-hooks"));
    // File pages reach no other file and nothing on the web.
    s.set_allow_file_access_from_file_urls(false);
    s.set_allow_universal_access_from_file_urls(false);
    s.set_javascript_can_open_windows_automatically(false);
    // WebKit's fixes for sites that refuse browsers they don't know.
    s.set_enable_site_specific_quirks(true);
    s.set_enable_webgl(true);
    // Task 45d: reader view turns markup scripts off for one load in one
    // tab, so every view has settings of its own, on by default.
    s.set_enable_javascript_markup(true);
    // Calls and the camera, asked per site (permissions.rs).
    s.set_enable_media_stream(true);
    s.set_enable_webrtc(true);
    hide_local_addresses(&s);
    if let Some(policy) = acceleration_policy(std::env::var("PIKKO_WEBKIT_ACCEL").ok().as_deref()) {
        s.set_hardware_acceleration_policy(policy);
    }
    s
}

/// WebRTC never shows a page the computer's own addresses: host ICE
/// candidates carry a random `.local` name (mDNS) instead. WebKit's feature
/// for it is turned on by name, whatever its default in this build; test
/// hooks log what was found (t_browser_tools checks the candidates).
fn hide_local_addresses(s: &Settings) {
    let Some(features) = Settings::all_features() else {
        return;
    };
    for i in 0..features.length() {
        let Some(f) = features.get(i) else { continue };
        let id = f.identifier().map(|i| i.to_string()).unwrap_or_default();
        if id.to_ascii_lowercase().contains("mdns") {
            if cfg!(feature = "test-hooks") {
                eprintln!(
                    "pikko-browser: feature {id} was {}",
                    if s.is_feature_enabled(&f) {
                        "on"
                    } else {
                        "off"
                    }
                );
            }
            s.set_feature_enabled(&f, true);
        }
    }
}

/// Test hooks only: `PIKKO_BROWSER_TEST_TRUST=HOST=PATH` trusts the
/// certificate in PATH for HOST alone (the rig has no certificate WebKit
/// would call valid). Always `None` without test hooks.
fn test_trust() -> Option<(String, std::path::PathBuf)> {
    if !cfg!(feature = "test-hooks") {
        return None;
    }
    let v = std::env::var("PIKKO_BROWSER_TEST_TRUST").ok()?;
    let (host, path) = v.split_once('=')?;
    Some((host.to_owned(), path.into()))
}

/// Test hooks only: whether `url`'s host is the one [`test_trust`] trusts.
pub fn trusted_by_test_hook(url: &str) -> bool {
    match (test_trust(), pikko_browser_core::Origin::from_url(url)) {
        (Some((host, _)), Some(origin)) => origin.scheme() == "https" && origin.host() == host,
        _ => false,
    }
}

/// Schemes only a frame inside a page may show, never the tab itself: a
/// `data:` or `blob:` page at the top would have no site to name.
const FRAME_ONLY_SCHEMES: [&str; 2] = ["data", "blob"];

/// What a page may not do: navigate to a scheme outside [`PAGE_SCHEMES`], or
/// put a `data:` or `blob:` page at the top of a tab (its own or a new one).
fn page_rules(view: &WebView) {
    view.connect_decide_policy(|_, decision, kind| match kind {
        PolicyDecisionType::NavigationAction | PolicyDecisionType::NewWindowAction => {
            let uri = decision
                .downcast_ref::<NavigationPolicyDecision>()
                .and_then(|d| d.navigation_action())
                .and_then(|a| a.request())
                .and_then(|r| r.uri())
                .map(|u| u.to_string())
                .unwrap_or_default();
            // A new window becomes a tab (Task 45c's `create` handler), on
            // the same rules as any page the tab shows.
            let allowed = if kind == PolicyDecisionType::NewWindowAction {
                top_may_show(&uri)
            } else {
                page_may_open(&uri)
            };
            if !allowed {
                decision.ignore();
                true
            } else {
                false
            }
        }
        // The tab's own document (not a frame's) is never data: or blob:.
        PolicyDecisionType::Response => {
            let top = decision
                .downcast_ref::<webkit6::ResponsePolicyDecision>()
                .filter(|d| d.is_main_frame_main_resource())
                .and_then(|d| d.request())
                .and_then(|r| r.uri())
                .is_some_and(|u| !top_may_show(&u));
            if top {
                decision.ignore();
            }
            top
        }
        _ => false,
    });
    // `create` (a link with a target) is the tab list's: it opens a tab,
    // never a window (tabs.rs). Permission requests are site permissions'
    // (Task 45d, permissions.rs); one no handler takes is refused by WebKit.
}

/// Whether a page view may navigate to `uri`.
pub fn page_may_open(uri: &str) -> bool {
    let scheme = uri.split_once(':').map(|(s, _)| s).unwrap_or_default();
    PAGE_SCHEMES.iter().any(|s| scheme.eq_ignore_ascii_case(s))
}

/// Whether the tab's own document may come from `uri`.
pub fn top_may_show(uri: &str) -> bool {
    let scheme = uri.split_once(':').map(|(s, _)| s).unwrap_or_default();
    page_may_open(uri)
        && !FRAME_ONLY_SCHEMES
            .iter()
            .any(|s| scheme.eq_ignore_ascii_case(s))
}

#[cfg(test)]
mod tests {
    use super::{page_may_open, top_may_show};

    #[test]
    fn pages_never_open_the_pikko_scheme() {
        for uri in [
            "pikko://app/browser/index.html",
            "PIKKO://shell/dock/",
            "steam://run/1",
            "",
            "no-scheme",
        ] {
            assert!(!page_may_open(uri), "{uri}");
        }
        for uri in [
            "https://example.com/",
            "http://127.0.0.1:8000/",
            "about:blank",
            "file:///home/asha/page.html",
        ] {
            assert!(page_may_open(uri), "{uri}");
        }
    }

    #[test]
    fn data_and_blob_only_in_frames() {
        for uri in [
            "data:text/html,<p>x</p>",
            "DATA:text/html,x",
            "blob:https://example.com/1",
        ] {
            assert!(page_may_open(uri), "a frame may show {uri}");
            assert!(!top_may_show(uri), "the tab never shows {uri}");
        }
        assert!(top_may_show("https://example.com/"));
        assert!(!top_may_show("pikko://app/browser/"));
    }
}
