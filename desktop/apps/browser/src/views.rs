//! The pages' web context and lasting session, never the chrome's.
//!
//! Stub of Task 45b's `views.rs` (the same names: `Profile`, `PageViews`,
//! `web_settings`), so 45d runs on its own branch. 45b's file replaces this
//! one when the branches meet. One difference matters to 45d: each page view
//! gets settings of its own (reader view turns scripts off for one load in
//! one tab, never in the others).

use std::path::PathBuf;

use gtk4::glib;
use webkit6::{NetworkSession, Settings, TLSErrorsPolicy, UserContentManager, WebContext, WebView};

/// Where the browser keeps what lasts.
pub struct Profile {
    /// `~/.local/share/pikko/browser`: history, bookmarks, `sites.sqlite`.
    pub data: PathBuf,
    /// `~/.cache/pikko/browser`.
    pub cache: PathBuf,
}

impl Profile {
    pub fn default_dirs() -> Profile {
        Profile {
            data: glib::user_data_dir().join("pikko").join("browser"),
            cache: glib::user_cache_dir().join("pikko").join("browser"),
        }
    }
}

/// The pages' own context and session.
pub struct PageViews {
    context: WebContext,
    session: NetworkSession,
    private: bool,
}

impl PageViews {
    pub fn new(profile: &Profile) -> PageViews {
        let context = WebContext::new();
        context.set_automation_allowed(false);
        let data = profile.data.join("web");
        let cache = profile.cache.join("web");
        let session = NetworkSession::new(data.to_str(), cache.to_str());
        session.set_tls_errors_policy(TLSErrorsPolicy::Fail);
        PageViews {
            context,
            session,
            private: false,
        }
    }

    /// A private window's: a context and a throwaway session of its own, so
    /// nothing reaches the disk (the name Task 45e uses).
    pub fn private() -> PageViews {
        let context = WebContext::new();
        context.set_automation_allowed(false);
        let session = NetworkSession::new_ephemeral();
        session.set_tls_errors_policy(TLSErrorsPolicy::Fail);
        PageViews {
            context,
            session,
            private: true,
        }
    }

    /// Whether these are a private window's pages (nothing is stored).
    pub fn is_private(&self) -> bool {
        self.private
    }

    /// A new page view, with settings of its own.
    pub fn create(&self) -> WebView {
        WebView::builder()
            .web_context(&self.context)
            .network_session(&self.session)
            .user_content_manager(&UserContentManager::new())
            .settings(&web_settings())
            .build()
    }

    pub fn context(&self) -> &WebContext {
        &self.context
    }

    pub fn session(&self) -> &NetworkSession {
        &self.session
    }
}

/// The settings every page view gets.
pub fn web_settings() -> Settings {
    let s = Settings::new();
    s.set_enable_javascript(true);
    s.set_enable_javascript_markup(true);
    s.set_enable_developer_extras(pikko_web_host::view::DEVELOPER_EXTRAS);
    s.set_allow_file_access_from_file_urls(false);
    s.set_allow_universal_access_from_file_urls(false);
    s.set_javascript_can_open_windows_automatically(false);
    s.set_enable_site_specific_quirks(true);
    s.set_enable_webgl(true);
    // Calls and the camera, asked per site (permissions.rs).
    s.set_enable_media_stream(true);
    s.set_enable_webrtc(true);
    hide_local_addresses(&s);
    if let Some(policy) = pikko_web_host::view::acceleration_policy(
        std::env::var("PIKKO_WEBKIT_ACCEL").ok().as_deref(),
    ) {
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
