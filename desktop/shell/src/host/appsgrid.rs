//! The Apps grid's side of the host (design 9.2.8, board Apps): the
//! sections from [`crate::services::appsource`], pin and unpin through the
//! `pinned-apps` setting (which the dock follows), and the phase-2 remove
//! hook. Only the grid's own page reaches these calls.
//!
//! - Pin and unpin only name an app the grid listed; anything else changes
//!   nothing.
//! - Remove is for made and web apps only, asked first on the page; built-in
//!   apps have no remove. A removed web app leaves the dock too. Made apps
//!   wait for agentd phase 2, and the hook says so.
//! - Nothing here sends anything anywhere; the "Describe an app to make" box
//!   is answered on the page.

use std::rc::Rc;
use std::time::Duration;

use gtk4::glib;
use gtk4::prelude::*;
use pikko_bridge::{AppGridItem, Call, Event, Surface};
use pikko_shell_core::dock::canonical_pin;
use serde_json::{Value, json};

use super::Host;
use crate::services::appsource::{self, AppItem, AppSource, Installed};
use crate::surfaces::dock;

const ONLY_IN_APPS_GRID: &str = "That's done in the Apps grid.";
/// How soon after it closes the grid's view is freed (not inside the
/// page's own call, so its reply still has a page to reach).
const FREE_SOON: Duration = Duration::from_millis(50);

fn view(items: Vec<AppItem>) -> Vec<AppGridItem> {
    items
        .into_iter()
        .map(|a| AppGridItem {
            desktop_id: a.desktop_id,
            name: a.name,
            pinned: a.pinned,
            kind: a.kind,
        })
        .collect()
}

impl Host {
    fn appsgrid_source(&self) -> Installed {
        // An old pin of Docs, Sheets or Slides is Office's pin: the dock
        // shows it as Office, so the grid does too.
        Installed {
            pinned: self
                .dock
                .borrow()
                .pinned()
                .iter()
                .map(|id| canonical_pin(id).to_owned())
                .collect(),
        }
    }

    /// What the page shows now.
    fn appsgrid_event(&self) -> Event {
        let source = self.appsgrid_source();
        Event::AppsGrid {
            builtin: view(source.builtin()),
            made: view(source.made()),
            web: view(source.web()),
            can_make: appsource::can_make(),
            store: appsource::store_installed(),
        }
    }

    /// The page is ready (or shows again): it gets everything.
    pub(super) fn appsgrid_opened(self: &Rc<Self>) {
        self.emit_to(Surface::AppsGrid, &self.appsgrid_event());
    }

    /// The grid closed: its view is freed soon (0 at rest).
    pub(super) fn appsgrid_closed(self: &Rc<Self>) {
        let host = Rc::downgrade(self);
        glib::timeout_add_local_once(FREE_SOON, move || {
            if let Some(host) = host.upgrade() {
                host.free_panel_view(Surface::AppsGrid);
            }
        });
    }

    /// The pinned apps changed (from here or elsewhere): a showing grid
    /// is sent again.
    pub(super) fn appsgrid_changed(self: &Rc<Self>) {
        let showing = self
            .panel_entry(Surface::AppsGrid)
            .is_some_and(|(w, v)| v.is_some() && w.is_visible());
        if showing {
            self.emit_to(Surface::AppsGrid, &self.appsgrid_event());
        }
    }

    /// Closes the grid, if it is open (an app was opened from it).
    pub(super) fn close_appsgrid(self: &Rc<Self>) {
        if let Some((w, _)) = self.panel_entry(Surface::AppsGrid) {
            self.hide_panel(&w);
        }
    }

    pub(super) fn appsgrid_call(
        self: &Rc<Self>,
        surface: Surface,
        call: Call,
    ) -> Result<Value, String> {
        if surface != Surface::AppsGrid {
            return Err(ONLY_IN_APPS_GRID.to_owned());
        }
        match call {
            Call::AppsGridList => {
                let ev = self.appsgrid_event();
                self.emit_to(Surface::AppsGrid, &ev);
                Ok(json!(true))
            }
            Call::AppsPin { desktop_id, on } => {
                let source = self.appsgrid_source();
                let listed = source
                    .builtin()
                    .iter()
                    .chain(source.made().iter())
                    .chain(source.web().iter())
                    .any(|a| a.desktop_id == desktop_id);
                if !listed {
                    return Err(appsource::NOT_LISTED.to_owned());
                }
                let settings = self.dock_settings.borrow();
                if on {
                    dock::pin(settings.as_ref(), &desktop_id)?;
                } else {
                    dock::unpin(settings.as_ref(), &desktop_id)?;
                }
                drop(settings);
                // The setting's own change tells the dock; the grid is told
                // here too, in case the value was already as asked.
                self.appsgrid_changed();
                Ok(json!(true))
            }
            Call::AppsRemove { id } => {
                appsource::remove(&self.appsgrid_source(), &id)?;
                // Its place in the dock goes with it.
                let settings = self.dock_settings.borrow();
                if let Err(why) = dock::unpin(settings.as_ref(), &id) {
                    eprintln!("pikko-shell: {why}");
                }
                drop(settings);
                self.appsgrid_changed();
                Ok(json!(true))
            }
            _ => Err(ONLY_IN_APPS_GRID.to_owned()),
        }
    }
}
