//! Site permissions (Task 45d): the camera, the microphone, the location and
//! notifications. A site's request is answered from what the person
//! remembered for that exact site; otherwise the chrome's permission bar
//! asks ("<site> wants to know your location.", "Allow", "Don't allow",
//! "Remember for this site"). Any other request (pointer lock, clipboard,
//! media keys, device lists, storage access, XR) is refused.
//!
//! - The site is the page the tab has committed, recorded when it commits
//!   and cleared when a navigation starts, never the address the tab is
//!   going to and never a word from the page. While no page is committed,
//!   every request is refused: a page that leaves for a site the person
//!   allowed can't ask in that site's name before it arrives.
//! - WebKitGTK's request doesn't say which frame asked, so a request from an
//!   embedded frame is shown and decided under the page's own address. A
//!   cross-origin frame reaches us only when the page let it (`allow=`),
//!   as WebKit applies the Permissions Policy first. `navigator.permissions
//!   .query` is answered by the same page's address, so the two agree.
//! - The same question from the same site waits once; at most 8 wait.
//! - The bar also asks "<site> wants to download …" for a download nobody
//!   clicked (`downloads.rs`), naming the page that led to it. WebKit's own
//!   download waits, paused, for the answer (so a form's POST isn't sent
//!   again), and is cancelled if the tab moves on first. It can't be
//!   remembered.
//! - A private window has no store: nothing is remembered, and the bar
//!   offers no "Remember for this site".

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::Path;
use std::rc::Rc;

use gtk4::glib;
use gtk4::prelude::*;
use pikko_app_bridge::PermissionAsk;
use pikko_browser_core::Origin;
use pikko_browser_core::permissions::{Permission, Permissions, question, site_name};
use webkit6::prelude::*;
use webkit6::{
    Download, GeolocationPermissionRequest, NotificationPermissionRequest, PermissionRequest,
    PermissionState, PermissionStateQuery, UserMediaPermissionRequest,
};

use crate::downloads;
use crate::window::Browser;

/// At most this many questions wait; any more are refused.
const MAX_WAITING: usize = 8;

/// A question waiting for the person's answer.
enum Waiting {
    /// One site's request (several, when it asked the same again).
    Site {
        requests: Vec<PermissionRequest>,
        origin: Origin,
        asked: Vec<Permission>,
    },
    /// A download nobody clicked, paused until the answer.
    Download {
        download: Download,
        name: String,
        /// The page that led to it, when known.
        site: Option<Origin>,
    },
}

pub struct SitePermissions {
    store: Option<Permissions>,
    waiting: RefCell<VecDeque<Waiting>>,
}

impl SitePermissions {
    /// The store in `<profile>/sites.sqlite`; `None` for a private window,
    /// which remembers nothing.
    pub fn open(sites: Option<&Path>) -> SitePermissions {
        let store = sites.and_then(|path| {
            Permissions::open(path)
                .inspect_err(|e| glib::g_warning!("pikko-browser", "site permissions: {e}"))
                .ok()
        });
        SitePermissions {
            store,
            waiting: RefCell::new(VecDeque::new()),
        }
    }

    /// The question the permission bar shows now.
    pub fn ask(&self) -> Option<PermissionAsk> {
        self.waiting.borrow().front().map(|w| match w {
            Waiting::Site { origin, asked, .. } => PermissionAsk {
                text: question(origin, asked),
                can_remember: self.store.is_some(),
            },
            Waiting::Download { name, site, .. } => PermissionAsk {
                text: match site {
                    Some(o) => format!("{} wants to download {name}.", site_name(o)),
                    None => format!("This site wants to download {name}."),
                },
                can_remember: false,
            },
        })
    }

    /// What was remembered for all of `asked`: allowed only if every one
    /// was, refused if any was, `None` when the person must be asked.
    fn remembered(&self, origin: &Origin, asked: &[Permission]) -> Option<bool> {
        let store = self.store.as_ref()?;
        let answers: Vec<Option<bool>> = asked.iter().map(|p| store.get(origin, *p)).collect();
        if answers.contains(&Some(false)) {
            Some(false)
        } else if answers.iter().all(|a| *a == Some(true)) {
            Some(true)
        } else {
            None
        }
    }
}

/// What a request asks for; `None` for the kinds the browser always refuses.
fn asked_for(request: &PermissionRequest) -> Option<Vec<Permission>> {
    if request
        .downcast_ref::<GeolocationPermissionRequest>()
        .is_some()
    {
        return Some(vec![Permission::Location]);
    }
    if request
        .downcast_ref::<NotificationPermissionRequest>()
        .is_some()
    {
        return Some(vec![Permission::Notifications]);
    }
    if let Some(media) = request.downcast_ref::<UserMediaPermissionRequest>() {
        let mut v = Vec::new();
        if media.is_for_video_device() {
            v.push(Permission::Camera);
        }
        if media.is_for_audio_device() {
            v.push(Permission::Microphone);
        }
        return (!v.is_empty()).then_some(v);
    }
    None
}

fn permission_named(name: &str) -> Option<Permission> {
    match name {
        "geolocation" => Some(Permission::Location),
        "notifications" => Some(Permission::Notifications),
        "camera" => Some(Permission::Camera),
        "microphone" => Some(Permission::Microphone),
        _ => None,
    }
}

/// Answers one tab's requests. A tab in the back is never asked about: its
/// request is answered from what was remembered, or refused (the bar only
/// ever asks for the page the person sees).
pub fn attach(b: &Rc<Browser>, view: &webkit6::WebView) {
    let weak = Rc::downgrade(b);
    view.connect_permission_request(move |view, request| {
        let Some(b) = weak.upgrade() else {
            request.deny();
            return true;
        };
        // That tab's committed page, never the address it is going to.
        let origin = b.committed_origin_of(view);
        let (Some(origin), Some(asked)) = (origin, asked_for(request)) else {
            request.deny();
            return true;
        };
        match b.permissions.remembered(&origin, &asked) {
            Some(true) => request.allow(),
            Some(false) => request.deny(),
            None if !b.is_front(view) => request.deny(),
            None => {
                let mut waiting = b.permissions.waiting.borrow_mut();
                let same = waiting.iter().position(|w| {
                    matches!(w, Waiting::Site { origin: o, asked: a, .. } if *o == origin && *a == asked)
                });
                if let Some(at) = same {
                    if let Some(Waiting::Site { requests, .. }) = waiting.get_mut(at) {
                        requests.push(request.clone());
                    }
                } else if waiting.len() >= MAX_WAITING {
                    request.deny();
                    return true;
                } else {
                    waiting.push_back(Waiting::Site {
                        requests: vec![request.clone()],
                        origin,
                        asked,
                    });
                }
                drop(waiting);
                b.emit_state();
            }
        }
        true
    });

    // `navigator.permissions.query()`: what was remembered for the
    // committed page, else "prompt".
    let weak = Rc::downgrade(b);
    view.connect_query_permission_state(move |view, query: &PermissionStateQuery| {
            let name = query.name().map(|n| n.to_string()).unwrap_or_default();
            let (Some(b), Some(p)) = (weak.upgrade(), permission_named(&name)) else {
                return false;
            };
            let origin = b.committed_origin_of(view);
            let state = match &origin {
                None => PermissionState::Denied,
                Some(o) => match b.permissions.remembered(o, &[p]) {
                    Some(true) => PermissionState::Granted,
                    Some(false) => PermissionState::Denied,
                    None => PermissionState::Prompt,
                },
            };
            if cfg!(feature = "test-hooks") {
                eprintln!(
                    "pikko-browser: permission query {name} for {} -> {state:?}",
                    origin.map(|o| o.to_string()).unwrap_or_default()
                );
            }
            query.finish(state);
            true
        });
}

/// A download nobody clicked waits, paused (no destination yet), for the
/// person's answer. Past 8 waiting questions it is cancelled.
pub fn ask_download(b: &Rc<Browser>, download: &Download, name: String) {
    {
        let mut waiting = b.permissions.waiting.borrow_mut();
        if waiting.len() >= MAX_WAITING {
            download.cancel();
            return;
        }
        waiting.push_back(Waiting::Download {
            download: download.clone(),
            name,
            site: b.leading_origin(),
        });
    }
    b.emit_state();
}

/// The person answered the question the bar shows.
pub fn answer(b: &Rc<Browser>, allow: bool, remember: bool) {
    let Some(w) = b.permissions.waiting.borrow_mut().pop_front() else {
        return;
    };
    match w {
        Waiting::Site {
            requests,
            origin,
            asked,
        } => {
            for r in &requests {
                if allow {
                    r.allow();
                } else {
                    r.deny();
                }
            }
            // A private window has no store, whatever the call says.
            if remember && let Some(store) = &b.permissions.store {
                for p in &asked {
                    if let Err(e) = store.set(&origin, *p, allow) {
                        glib::g_warning!("pikko-browser", "permission not kept: {e}");
                    }
                }
            }
        }
        Waiting::Download { download, name, .. } => {
            if allow {
                // WebKit's own download goes on (its POST is not sent again).
                downloads::resume(b, &download, &name);
            } else {
                download.cancel();
            }
        }
    }
    b.emit_state();
}

/// The tab moved on: every question still waiting is refused, and a
/// download waiting for one is cancelled.
pub fn page_left(b: &Rc<Browser>) {
    let gone: Vec<Waiting> = b.permissions.waiting.borrow_mut().drain(..).collect();
    for w in gone {
        match w {
            Waiting::Download { download, .. } => download.cancel(),
            Waiting::Site { requests, .. } => {
                for r in requests {
                    r.deny();
                }
            }
        }
    }
}
