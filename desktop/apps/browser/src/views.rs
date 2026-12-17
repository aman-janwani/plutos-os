//! The page views' context and session (Task 45b's `PageViews`), as far as
//! Task 45c needs them. 45b's own views.rs replaces this file: it keeps the
//! same names (`Profile`, `PageViews::new`, `PageViews::create`,
//! `web_settings`), so the tabs code is unchanged by the swap.

use std::path::PathBuf;

use webkit6::{NetworkSession, Settings, TLSErrorsPolicy, WebContext, WebView};

/// Where the browser keeps what lasts (history, bookmarks, the session file)
/// and what it can lose (the cache).
#[derive(Debug, Clone)]
pub struct Profile {
    pub data: PathBuf,
    pub cache: PathBuf,
}

impl Profile {
    /// `~/.local/share/pikko/browser` and `~/.cache/pikko/browser`.
    pub fn default_dirs() -> Profile {
        Profile {
            data: gtk4::glib::user_data_dir().join("pikko/browser"),
            cache: gtk4::glib::user_cache_dir().join("pikko/browser"),
        }
    }

    /// Makes both folders, the person's alone (0700).
    pub fn ensure(&self) -> std::io::Result<()> {
        for d in [&self.data, &self.cache] {
            std::fs::create_dir_all(d)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700))?;
            }
        }
        Ok(())
    }
}

/// The web context and lasting session every tab shares: never the
/// chrome's.
pub struct PageViews {
    context: WebContext,
    session: NetworkSession,
}

impl PageViews {
    pub fn new(profile: &Profile) -> PageViews {
        let context = WebContext::new();
        context.set_automation_allowed(false);
        let session = NetworkSession::new(profile.data.to_str(), profile.cache.to_str());
        session.set_tls_errors_policy(TLSErrorsPolicy::Fail);
        #[cfg(feature = "test-hooks")]
        if let Ok(proxy) = std::env::var("PIKKO_BROWSER_TEST_PROXY") {
            // The rig counts what the page session sends (t_browser_tabs.sh).
            let settings = webkit6::NetworkProxySettings::new(Some(&proxy), &[]);
            session.set_proxy_settings(webkit6::NetworkProxyMode::Custom, Some(&settings));
        }
        PageViews { context, session }
    }

    /// A new tab's view.
    pub fn create(&self) -> WebView {
        WebView::builder()
            .web_context(&self.context)
            .network_session(&self.session)
            .settings(&web_settings())
            .build()
    }

    /// The view for a page a tab's page opened (a link with a target): it
    /// shares the opener's web process, context and session, as WebKit
    /// requires for `window.opener`.
    pub fn create_related(&self, opener: &WebView) -> WebView {
        WebView::builder()
            .related_view(opener)
            .settings(&web_settings())
            .build()
    }
}

/// Every page's settings: scripts on; pages never open windows by themselves;
/// file pages reach no other file.
pub fn web_settings() -> Settings {
    let s = Settings::new();
    s.set_enable_javascript(true);
    s.set_javascript_can_open_windows_automatically(false);
    s.set_allow_file_access_from_file_urls(false);
    s.set_allow_universal_access_from_file_urls(false);
    s.set_enable_developer_extras(false);
    s
}
