//! Ready-made web apps: one well-known website in a window of its own
//! (`pikko-browser --web-app <id>`, from the list in `pikko_webapps::ready`).
//!
//! - **An app of its own.** Each one is a separate process with its own
//!   app id (`org.pikkoos.WebApp.GitHub`), so the dock, the window list and
//!   the assistant's rights tell it from Plutos Browser and from every other
//!   web app. Two processes can't share one cookie store, so each keeps its
//!   own lasting session (`Profile::for_web_app`): a sign-in stays, and stays
//!   in that app. Saved passwords are the keyring's, so a sign-in saved in one
//!   is offered in the others on the same site.
//! - **Still the browser.** The page has everything a tab has: WebKit's
//!   sandbox, the tracker list, certificate errors with no way on, site
//!   permissions, downloads. The user agent is WebKit's own: the site sees
//!   the browser it is talking to, and nothing here hides it.
//! - **The real site always shows.** There is no address bar to type in, but
//!   the bar shows the lock and the host of the page on screen, from the
//!   browser's own record.
//! - **Links to other sites** the person clicks open in their web browser
//!   ([`link_goes`]). A form or the page's own move to another site stays: a
//!   sign-in may pass through a company's own sign-in page.
//! - **Notifications** a site is allowed to show go out under the web app's
//!   own name, and a click brings its window back ([`Notices`]). They come
//!   only while the app is open: WebKitGTK gives a program no web push.
//! - **When Google says no.** Google may refuse a sign-in in a browser it
//!   doesn't know ([`sign_in_refused`]). The app says so and offers Firefox.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gio, glib};
use pikko_browser_core::Origin;
use pikko_webapps::ready::ReadyApp;
use webkit6::prelude::*;
use webkit6::{NavigationPolicyDecision, NavigationType, PolicyDecisionType, WebView};

use crate::window::Browser;

/// The option that opens one.
pub const OPTION: &str = "--web-app";
/// The application action a click on a notification runs, with its number.
pub const NOTICE_ACTION: &str = "web-notification";
/// The most notifications kept for a click; the oldest goes first.
const MAX_NOTICES: usize = 20;
/// The longest title and text taken from a page, in characters.
const MAX_NOTICE_TITLE: usize = 120;
const MAX_NOTICE_BODY: usize = 500;

/// Where a page's move to an address goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Goes {
    /// It opens in the app's own window.
    Stays,
    /// It opens in the person's web browser.
    ToBrowser,
}

/// Whether `host` is one of the app's own sites. Test hooks only: the host
/// of `PIKKO_BROWSER_TEST_HOME` is too.
fn owns(app: &ReadyApp, host: &str) -> bool {
    app.owns(host)
        || (cfg!(feature = "test-hooks")
            && std::env::var("PIKKO_BROWSER_TEST_HOME")
                .ok()
                .and_then(|u| Origin::from_url(&u))
                .is_some_and(|o| o.host() == host))
}

/// Where a move to `url` goes. Only a web address on another site that the
/// person asked for by clicking a link (`clicked`) leaves the app.
pub fn link_goes(app: &ReadyApp, url: &str, clicked: bool) -> Goes {
    match Origin::from_url(url) {
        Some(o) if clicked && !owns(app, o.host()) => Goes::ToBrowser,
        _ => Goes::Stays,
    }
}

/// Whether `url` is Google's page that refuses to sign a person in from a
/// browser it doesn't accept ("This browser or app may not be secure").
pub fn sign_in_refused(url: &str) -> bool {
    let Some(o) = Origin::from_url(url) else {
        return false;
    };
    let path = url.split(['?', '#']).next().unwrap_or_default();
    o.scheme() == "https"
        && o.host() == "accounts.google.com"
        && path.trim_end_matches('/').ends_with("/signin/rejected")
}

/// The window's title: the app's name on its own sites, with the site in
/// front anywhere else, so no other page can pass as the app.
pub fn title(app: &ReadyApp, committed: &str) -> String {
    match Origin::from_url(committed) {
        Some(o) if !owns(app, o.host()) => format!("{} – {}", o.host(), app.name),
        _ => app.name.to_owned(),
    }
}

/// Watches one page view of a web app's window.
pub fn attach(b: &Rc<Browser>, app: &'static ReadyApp, view: &WebView) {
    let weak = Rc::downgrade(b);
    view.connect_decide_policy(move |view, decision, kind| {
        if !matches!(
            kind,
            PolicyDecisionType::NavigationAction | PolicyDecisionType::NewWindowAction
        ) {
            return false;
        }
        let Some(action) = decision
            .downcast_ref::<NavigationPolicyDecision>()
            .and_then(|d| d.navigation_action())
        else {
            return false;
        };
        let Some(url) = action.request().and_then(|r| r.uri()) else {
            return false;
        };
        // A new window from a click may be a script's (`window.open`): it
        // is the person's all the same.
        let clicked = action.is_user_gesture()
            && (kind == PolicyDecisionType::NewWindowAction
                || action.navigation_type() == NavigationType::LinkClicked);
        if link_goes(app, &url, clicked) == Goes::Stays {
            return false;
        }
        decision.ignore();
        if let Some(b) = weak.upgrade() {
            b.leave_app(view, &url);
        }
        true
    });

    let weak = Rc::downgrade(b);
    view.connect_show_notification(move |view, notice| {
        if let Some(b) = weak.upgrade() {
            // WebKit shows a page's notification only once the person has
            // allowed that site (permissions.rs).
            b.notices.show(&b, view, notice);
        }
        // Handled: WebKit doesn't show one of its own.
        true
    });
}

/// The notifications a click may still answer.
#[derive(Default)]
pub struct Notices {
    kept: RefCell<VecDeque<(u64, WebView, webkit6::Notification)>>,
}

/// `text` as one short plain string.
fn short(text: Option<glib::GString>, most: usize) -> String {
    text.unwrap_or_default()
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(most)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn notice_id(number: u64) -> String {
    format!("web-{number}")
}

impl Notices {
    /// Sends a page's notification out as the app's own.
    fn show(&self, b: &Rc<Browser>, view: &WebView, notice: &webkit6::Notification) {
        let (Some(app), Some(web_app)) = (b.application(), b.web_app()) else {
            return;
        };
        let number = notice.id();
        let title = short(notice.title(), MAX_NOTICE_TITLE);
        let out = gio::Notification::new(if title.is_empty() {
            web_app.name
        } else {
            &title
        });
        let body = short(notice.body(), MAX_NOTICE_BODY);
        out.set_body((!body.is_empty()).then_some(body.as_str()));
        out.set_default_action_and_target_value(
            &format!("app.{NOTICE_ACTION}"),
            Some(&number.to_variant()),
        );
        app.send_notification(Some(&notice_id(number)), &out);

        let weak = Rc::downgrade(b);
        notice.connect_closed(move |n| {
            if let Some(b) = weak.upgrade() {
                b.notices.forget(&b, n.id());
            }
        });
        let oldest = {
            let mut kept = self.kept.borrow_mut();
            kept.retain(|(id, _, _)| *id != number);
            kept.push_back((number, view.clone(), notice.clone()));
            (kept.len() > MAX_NOTICES)
                .then(|| kept.pop_front())
                .flatten()
        };
        // Let go outside the borrow.
        drop(oldest);
    }

    fn forget(&self, b: &Browser, number: u64) {
        let gone = {
            let mut kept = self.kept.borrow_mut();
            let at = kept.iter().position(|(id, _, _)| *id == number);
            at.and_then(|i| kept.remove(i))
        };
        if gone.is_some()
            && let Some(app) = b.application()
        {
            app.withdraw_notification(&notice_id(number));
        }
    }

    /// The person clicked a notification: its page is told, and comes to the
    /// front.
    pub fn clicked(&self, b: &Rc<Browser>, number: u64) {
        let found = self
            .kept
            .borrow()
            .iter()
            .find(|(id, _, _)| *id == number)
            .map(|(_, v, n)| (v.clone(), n.clone()));
        if let Some((view, notice)) = found {
            if let Some(tabs) = b.tabs()
                && let Some(id) = tabs.id_of(&view)
            {
                tabs.switch(id);
            }
            notice.clicked();
        }
        b.window.present();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pikko_webapps::ready::by_id;

    #[test]
    fn a_clicked_link_to_another_site_leaves_and_nothing_else_does() {
        let gmail = by_id("gmail").unwrap();
        for (url, clicked, goes) in [
            ("https://example.com/offer", true, Goes::ToBrowser),
            ("http://example.com/", true, Goes::ToBrowser),
            // Google's own redirector is not Gmail.
            (
                "https://www.google.com/url?q=https://example.com",
                true,
                Goes::ToBrowser,
            ),
            (
                "https://mail.google.com.evil.example/",
                true,
                Goes::ToBrowser,
            ),
            ("https://mail.google.com/mail/u/1/", true, Goes::Stays),
            (
                "https://accounts.google.com/ServiceLogin",
                true,
                Goes::Stays,
            ),
            // A company's own sign-in page, reached by a form or a redirect.
            ("https://login.example.com/saml", false, Goes::Stays),
            // Not web addresses: the page rules decide (views.rs).
            ("about:blank", true, Goes::Stays),
            ("mailto:asha@example.com", true, Goes::Stays),
        ] {
            assert_eq!(link_goes(gmail, url, clicked), goes, "{url}");
        }
    }

    #[test]
    fn the_refusal_is_googles_own_page_only() {
        assert!(sign_in_refused(
            "https://accounts.google.com/v3/signin/rejected?rrk=46&hl=en"
        ));
        assert!(sign_in_refused(
            "https://accounts.google.com/signin/rejected"
        ));
        for url in [
            "https://accounts.google.com/v3/signin/identifier?x=/signin/rejected",
            "https://accounts.google.com.evil.example/signin/rejected",
            "http://accounts.google.com/signin/rejected",
            "https://example.com/signin/rejected",
            "",
        ] {
            assert!(!sign_in_refused(url), "{url}");
        }
    }

    #[test]
    fn another_sites_page_never_has_the_apps_name_alone() {
        let github = by_id("github").unwrap();
        assert_eq!(title(github, "https://github.com/a/b"), "GitHub");
        assert_eq!(title(github, ""), "GitHub");
        assert_eq!(
            title(github, "https://login.example.com/saml"),
            "login.example.com – GitHub"
        );
    }

    #[test]
    fn no_ready_made_app_needs_what_webkit_lacks() {
        for a in pikko_webapps::ready::READY {
            let o = Origin::from_url(a.start).unwrap();
            assert_eq!(
                pikko_browser_core::handoff::known_site(&o),
                None,
                "{} is on the known-sites list",
                a.id
            );
        }
    }
}
