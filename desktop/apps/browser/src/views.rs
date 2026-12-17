//! Page views: a web context and network session of the pages' own, never
//! the chrome's.
//!
//! Task 45b owns this file (`Profile`, `PageViews::new`, `web_settings`).
//! This branch (45e) carries only the part of it private windows and the
//! tracker list need, so the branches fit together: `PageViews::private`,
//! `PageViews::is_private`, and the two calls into `filters` (the list on
//! every page's content manager, tracking prevention on every session).

use std::path::PathBuf;

use gtk4::glib;
use webkit6::{NetworkSession, Settings, TLSErrorsPolicy, UserContentManager, WebContext, WebView};

use crate::filters;

/// Where the lasting session keeps what it keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub data: PathBuf,
    pub cache: PathBuf,
}

impl Profile {
    /// `~/.local/share/pikko/browser` and `~/.cache/pikko/browser` (the XDG
    /// folders when they are set).
    pub fn default_dirs() -> Profile {
        Profile {
            data: glib::user_data_dir().join("pikko").join("browser"),
            cache: glib::user_cache_dir().join("pikko").join("browser"),
        }
    }
}

/// One web context and one network session for a set of pages.
pub struct PageViews {
    context: WebContext,
    session: NetworkSession,
    private: bool,
}

impl PageViews {
    /// The lasting session in `profile` (Task 45b), with tracking prevention.
    pub fn new(profile: &Profile) -> PageViews {
        let session = NetworkSession::new(
            Some(&profile.data.to_string_lossy()),
            Some(&profile.cache.to_string_lossy()),
        );
        let views = PageViews::with(session, false);
        filters::enable_itp(&views.session, "lasting");
        views
    }

    /// A private window's pages (Task 45e): a context of their own and a
    /// throwaway session, so nothing is written to disk and nothing is
    /// shared with any other window, private or not. Tracking prevention is
    /// on here too; it keeps what it learns in memory only.
    pub fn private() -> PageViews {
        let views = PageViews::with(NetworkSession::new_ephemeral(), true);
        filters::enable_itp(&views.session, "private");
        views
    }

    fn with(session: NetworkSession, private: bool) -> PageViews {
        session.set_tls_errors_policy(TLSErrorsPolicy::Fail);
        let context = WebContext::new();
        context.set_automation_allowed(false);
        PageViews {
            context,
            session,
            private,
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

    /// A new page view, with the tracker list on its content manager. Load
    /// nothing into it before `filters::when_ready`.
    pub fn create(&self) -> WebView {
        let manager = UserContentManager::new();
        filters::attach(&manager);
        WebView::builder()
            .web_context(&self.context)
            .network_session(&self.session)
            .user_content_manager(&manager)
            .settings(&web_settings())
            .build()
    }
}

/// The pages' settings. Task 45b owns the full set; this is the part every
/// page needs from the start.
pub fn web_settings() -> Settings {
    let s = Settings::new();
    s.set_enable_developer_extras(pikko_web_host::view::DEVELOPER_EXTRAS);
    s.set_allow_file_access_from_file_urls(false);
    s.set_allow_universal_access_from_file_urls(false);
    s.set_javascript_can_open_windows_automatically(false);
    s
}
