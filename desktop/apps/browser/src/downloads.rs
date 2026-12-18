//! Downloads (Task 45d), from the pages' own network session into
//! `~/Downloads`, through `pikko_browser_core::downloads` (a free name,
//! written as `<name>.part` until finished).
//!
//! A download never runs anything by itself:
//! - A download the person didn't lead to (no click on the page in the last
//!   5 seconds, and not the address they opened) waits, paused, for "<site>
//!   wants to download …" (`permissions.rs`).
//! - The one file the browser opens on its own is a PDF the person opened (a
//!   main-frame response of `application/pdf`). It is kept under a name
//!   ending in `.pdf`, and handed to the app set for `application/pdf`
//!   (Plutos's Viewer, `pikko-app viewer <file>`) only if it starts with
//!   `%PDF-`. The server's name and type never choose the app.
//! - Every other file opens only when the person clicks it in the list, and
//!   only the kinds on `may_open`'s list; anything else opens its folder.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::prelude::*;
use gtk4::{gio, glib};
use pikko_app_bridge::{DownloadItem, DownloadOp, DownloadState};
use pikko_browser_core::downloads::{
    DownloadId, DownloadStatus, Downloads, is_pdf, may_open, pdf_name, safe_name,
};
use serde_json::Value;
use webkit6::prelude::*;
use webkit6::{Download, PolicyDecisionType, ResponsePolicyDecision};

use crate::window::Browser;

const PDF: &str = "application/pdf";
/// A click on the page this recently leads to a download.
const CLICK_WINDOW: Duration = Duration::from_secs(5);

pub struct DownloadList {
    list: RefCell<Downloads>,
    /// The ones still running, to cancel.
    live: RefCell<HashMap<u32, Download>>,
    /// Addresses of PDF responses in the tab: opened when done (if led to).
    pdfs: RefCell<HashSet<String>>,
    /// Addresses the person opened themselves (typed, a bookmark, "Allow").
    approved: RefCell<HashSet<String>>,
    /// The person's last click on the page.
    last_click: Cell<Option<Instant>>,
}

impl Default for DownloadList {
    fn default() -> DownloadList {
        DownloadList::new()
    }
}

impl DownloadList {
    pub fn new() -> DownloadList {
        DownloadList {
            list: RefCell::new(Downloads::new()),
            live: RefCell::new(HashMap::new()),
            pdfs: RefCell::new(HashSet::new()),
            approved: RefCell::new(HashSet::new()),
            last_click: Cell::new(None),
        }
    }

    /// The person opened `uri` themselves: a download from it needs no question.
    pub fn approve(&self, uri: &str) {
        self.approved.borrow_mut().insert(uri.to_owned());
    }

    /// The person clicked on the page.
    pub fn clicked(&self) {
        self.last_click.set(Some(Instant::now()));
    }

    fn led_to(&self, uris: &[&str]) -> bool {
        let mut approved = self.approved.borrow_mut();
        let by_address = uris.iter().any(|u| approved.remove(*u));
        by_address
            || self
                .last_click
                .get()
                .is_some_and(|t| t.elapsed() <= CLICK_WINDOW)
    }

    /// The list as the chrome shows it: names only.
    pub fn items(&self) -> Vec<DownloadItem> {
        self.list
            .borrow()
            .list()
            .into_iter()
            .map(|v| DownloadItem {
                id: v.id,
                name: v.name,
                state: match v.status {
                    DownloadStatus::Running => DownloadState::Running,
                    DownloadStatus::Done => DownloadState::Done,
                    DownloadStatus::Failed => DownloadState::Failed,
                },
                received: v.received,
                total: v.total,
                note: v.note,
            })
            .collect()
    }
}

/// `~/Downloads` (the person's own, localised one when there is one).
pub fn folder() -> PathBuf {
    glib::user_special_dir(glib::UserDirectory::Downloads)
        .unwrap_or_else(|| glib::home_dir().join("Downloads"))
}

/// One tab's view: a PDF the person opened is downloaded, then shown in
/// the Viewer; a type WebKit can't show is downloaded.
pub fn attach_view(b: &Rc<Browser>, view: &webkit6::WebView) {
    let weak = Rc::downgrade(b);
    view.connect_decide_policy(move |_, decision, kind| {
        if kind != PolicyDecisionType::Response {
            return false;
        }
        let Some(r) = decision.downcast_ref::<ResponsePolicyDecision>() else {
            return false;
        };
        let Some(response) = r.response() else {
            return false;
        };
        if !r.is_main_frame_main_resource() {
            return false;
        }
        let mime = response
            .mime_type()
            .map(|m| m.to_ascii_lowercase())
            .unwrap_or_default();
        if mime == PDF {
            if let (Some(b), Some(uri)) = (weak.upgrade(), response.uri()) {
                b.downloads.pdfs.borrow_mut().insert(uri.to_string());
            }
            decision.download();
            return true;
        }
        // WebKit's own answer to a type it can't show is to drop it; a
        // browser downloads it. (An attachment is downloaded by WebKit's.)
        if !r.is_mime_type_supported() {
            decision.download();
            return true;
        }
        false
    });
}

/// The window's pages' session: every download starts here.
pub fn attach_session(b: &Rc<Browser>, session: &webkit6::NetworkSession) {
    let weak = Rc::downgrade(b);
    session.connect_download_started(move |_, download| {
            let weak = weak.clone();
            download.connect_decide_destination(move |d, suggested| {
                let Some(b) = weak.upgrade() else {
                    d.cancel();
                    return true;
                };
                let request = d.request().and_then(|r| r.uri()).map(|u| u.to_string());
                let response = d.response().and_then(|r| r.uri()).map(|u| u.to_string());
                let uris: Vec<&str> = [&request, &response]
                    .into_iter()
                    .flatten()
                    .map(String::as_str)
                    .collect();
                let pdf = {
                    let mut pdfs = b.downloads.pdfs.borrow_mut();
                    uris.iter().fold(false, |found, u| pdfs.remove(*u) || found)
                };
                let name = if pdf {
                    pdf_name(suggested)
                } else {
                    safe_name(suggested)
                };
                if !b.downloads.led_to(&uris) {
                    // Nobody clicked: ask first. The download waits, paused
                    // with no destination, for the answer; "Allow" goes on
                    // with this same download (a PDF is then kept, not opened).
                    crate::permissions::ask_download(&b, d, name);
                    return true;
                }
                begin(&b, d, &name, pdf);
                true
            });
        });
}

/// The download has a name: give it a free one in the folder and follow it.
fn begin(b: &Rc<Browser>, d: &Download, name: &str, open_when_done: bool) {
    let part = b.downloads.list.borrow_mut().start(name, &folder());
    let Some(id) = b.downloads.list.borrow().id_of(&part) else {
        // No free name: the list says so in plain words.
        d.cancel();
        b.emit_state();
        return;
    };
    // The .part file exists (it holds the name), so WebKit may write over it.
    d.set_allow_overwrite(true);
    d.set_destination(&part.to_string_lossy());
    b.downloads.live.borrow_mut().insert(id.0, d.clone());

    let failed = Rc::new(Cell::new(false));
    let weak = Rc::downgrade(b);
    d.connect_received_data(move |d, _| {
        if let Some(b) = weak.upgrade() {
            let total = d.response().map(|r| r.content_length()).filter(|n| *n > 0);
            b.downloads
                .list
                .borrow_mut()
                .progress(id, d.received_data_length(), total);
            b.emit_state();
        }
    });
    let weak = Rc::downgrade(b);
    let f = failed.clone();
    d.connect_failed(move |_, e| {
        f.set(true);
        glib::g_debug!("pikko-browser", "download failed: {e}");
        if let Some(b) = weak.upgrade() {
            b.downloads.live.borrow_mut().remove(&id.0);
            b.downloads.list.borrow_mut().fail(id);
            b.emit_state();
        }
    });
    let weak = Rc::downgrade(b);
    d.connect_finished(move |_| {
        // WebKit says "finished" after "failed" too.
        if failed.get() {
            return;
        }
        let Some(b) = weak.upgrade() else { return };
        b.downloads.live.borrow_mut().remove(&id.0);
        let done = b.downloads.list.borrow_mut().finish(id);
        b.emit_state();
        match done {
            Ok(path) if open_when_done => {
                if is_pdf(&path) {
                    open_pdf(&path);
                } else {
                    b.downloads
                        .list
                        .borrow_mut()
                        .set_note(id, "Not opened: this isn't a PDF file.");
                    b.emit_state();
                }
            }
            Ok(_) => {}
            Err(e) => glib::g_warning!("pikko-browser", "download not kept: {e}"),
        }
    });
    b.emit_state();
}

/// "Allow" on "<site> wants to download …": WebKit's paused download goes
/// on, with its name in the folder.
pub fn resume(b: &Rc<Browser>, d: &Download, name: &str) {
    begin(b, d, name, false);
}

/// A PDF goes to the app set for `application/pdf` (Plutos's Viewer), never
/// to the app a server's file name would pick.
fn open_pdf(path: &Path) {
    let Some(app) = gio::AppInfo::default_for_type(PDF, false) else {
        glib::g_warning!("pikko-browser", "no app opens PDF files");
        return;
    };
    if let Err(e) = app.launch(&[gio::File::for_path(path)], gio::AppLaunchContext::NONE) {
        glib::g_warning!("pikko-browser", "could not open the PDF: {e}");
    }
}

/// Hands a file to the app the person set for its type, on their click.
/// Only the kinds on `may_open`'s list; anything else opens its folder.
fn open_in_its_app(path: &Path) {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !may_open(&name) {
        show_folder(path.parent().unwrap_or(path));
        return;
    }
    let (kind, _) = gio::content_type_guess(Some(path), None::<&[u8]>);
    let Some(app) = gio::AppInfo::default_for_type(&kind, false) else {
        glib::g_warning!("pikko-browser", "no app opens {kind}");
        return;
    };
    if let Err(e) = app.launch(&[gio::File::for_path(path)], gio::AppLaunchContext::NONE) {
        glib::g_warning!("pikko-browser", "could not open the download: {e}");
    }
}

fn show_folder(dir: &Path) {
    let uri = gio::File::for_path(dir).uri();
    if let Err(e) = gio::AppInfo::launch_default_for_uri(&uri, gio::AppLaunchContext::NONE) {
        glib::g_warning!("pikko-browser", "could not open the folder: {e}");
    }
}

/// `AppCall::BrowserDownloads`.
pub fn op(b: &Rc<Browser>, op: DownloadOp) -> Result<Value, String> {
    match op {
        DownloadOp::Open { id } => {
            let path = b.downloads.list.borrow().path(DownloadId(id));
            let Some(path) = path else {
                return Err("That download isn't finished.".into());
            };
            open_in_its_app(&path);
        }
        DownloadOp::Show { id } => {
            let dir = b.downloads.list.borrow().folder(DownloadId(id));
            show_folder(&dir.unwrap_or_else(folder));
        }
        DownloadOp::Cancel { id } => {
            let d = b.downloads.live.borrow_mut().remove(&id);
            match d {
                // Its "failed" handler marks it and removes the .part file.
                Some(d) => d.cancel(),
                None => return Err("That download isn't running.".into()),
            }
        }
        DownloadOp::Clear => b.downloads.list.borrow_mut().clear_finished(),
    }
    b.emit_state();
    Ok(Value::Null)
}
