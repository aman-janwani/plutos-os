//! Computer control's side of the host: the bar's state and what follows
//! from it (the menu bar's dot, the notification hold, the sharing poll),
//! the events the helper takes, and the guard. The D-Bus service is
//! `services::computer_control`; the pure parts are `pikko_shell_core::cc`.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use gtk4_layer_shell::{KeyboardMode, LayerShell};
use pikko_bridge::Surface;
use pikko_shell_core::cc::{BarPress, CcError, bar_event, keyboard_exclusive};
use pikko_shell_core::notify::HoldReason;

use super::Host;
use super::layer;
use crate::native::secret_prompt;
use crate::services::computer_control::{POLKIT_APP_IDS, shared_now};
use crate::surfaces::ccbar;

/// How often a session or look checks for a share.
const SHARE_EVERY: Duration = Duration::from_secs(2);
/// How often the watchdog looks for a silent helper.
const DOG_EVERY: Duration = Duration::from_millis(100);
/// A share answer older than this is asked again.
const SHARE_FRESH: Duration = Duration::from_millis(2500);

/// What `Guard()` answers.
pub struct Guard {
    pub locked: bool,
    pub shared: bool,
    pub system_prompt: bool,
    pub protected_focus: bool,
    /// `(x, y, width, height, what)` in layout points.
    pub protected: Vec<(f64, f64, f64, f64, String)>,
}

impl Host {
    /// A call the service answered, from `sender` on `conn`. It tells the
    /// watchdog the helper is alive, and makes sure the helper's bus name is
    /// watched: when it goes (the helper died or agentd closed it) the bar
    /// and the holds clear at once, without waiting for the silence.
    pub fn cc_counted(self: &Rc<Self>, conn: &gio::DBusConnection, sender: &str) {
        self.cc_calls.set(self.cc_calls.get().saturating_add(1));
        self.cc.borrow_mut().heard(Instant::now());
        if self
            .cc_watch
            .borrow()
            .as_ref()
            .is_some_and(|(name, _)| name == sender)
        {
            return;
        }
        let host = Rc::downgrade(self);
        let name = sender.to_owned();
        let id = gio::bus_watch_name_on_connection(
            conn,
            sender,
            gio::BusNameWatcherFlags::NONE,
            |_, _, _| {},
            move |_, gone| {
                if let Some(host) = host.upgrade() {
                    host.cc_helper_gone(gone);
                }
            },
        );
        if let Some((_, old)) = self.cc_watch.borrow_mut().replace((name, id)) {
            gio::bus_unwatch_name(old);
        }
    }

    /// The bus name `name` has no owner any more. If it was the helper we
    /// were listening to, the watchdog clears the bar and the holds after
    /// two seconds with no call.
    fn cc_helper_gone(self: &Rc<Self>, name: &str) {
        let current = self
            .cc_watch
            .borrow()
            .as_ref()
            .is_some_and(|(n, _)| n == name);
        if !current {
            return;
        }
        if let Some((_, id)) = self.cc_watch.borrow_mut().take() {
            // Not from inside its own callback.
            glib::idle_add_local_once(move || gio::bus_unwatch_name(id));
        }
        // Not at once: it hides if no helper calls again within two seconds.
        self.cc.borrow_mut().helper_vanished(Instant::now());
    }

    /// Hides the bar and frees the holds because nothing is driving them.
    /// A bar that is already hidden stays as it is.
    fn cc_clear_dead(self: &Rc<Self>, why: &str) {
        // Teaching marks go with a helper that went, whatever the bar shows.
        self.teach_session_over();
        if self.cc.borrow().view().state == pikko_shell_core::cc::BarState::Hidden {
            return;
        }
        eprintln!("pikko-shell: {why}; hiding the computer-control bar");
        let _ = self.cc_bar("hidden", "");
    }

    /// Runs the silence check every [`DOG_EVERY`] while a bar or the dot is up.
    fn cc_watchdog(self: &Rc<Self>, on: bool) {
        let mut timer = self.cc_dog.borrow_mut();
        if !on {
            if let Some(id) = timer.take() {
                id.remove();
            }
            return;
        }
        if timer.is_some() {
            return;
        }
        let host = Rc::downgrade(self);
        *timer = Some(glib::timeout_add_local(DOG_EVERY, move || {
            let Some(host) = host.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let overdue = host.cc.borrow().helper_overdue(Instant::now());
            if overdue {
                // This source is removed by the hide below; stop it here too.
                host.cc_dog.borrow_mut().take();
                host.cc_clear_dead("agentd and its helper have gone quiet");
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        }));
    }

    /// `Bar(state, text)`.
    pub fn cc_bar(self: &Rc<Self>, state: &str, text: &str) -> Result<(), CcError> {
        let view = self
            .cc
            .borrow_mut()
            .apply_bar(state, text, Instant::now())?;
        if self.menubar.borrow_mut().set_looking(view.looking) {
            self.menubar_changed();
        }
        self.notifications
            .set_hold(HoldReason::ComputerControl, view.hold);
        self.cc_show_bars();
        if view.state == pikko_shell_core::cc::BarState::Hidden {
            self.teach_session_over();
        }
        self.cc_poll(view.looking || view.bar);
        self.cc_watchdog(view.bar || view.looking);
        Ok(())
    }

    /// The bar follows the state: one per screen while a session shows
    /// one, none (and no view) otherwise.
    fn cc_show_bars(self: &Rc<Self>) {
        let monitors: Vec<gdk::Monitor> = gdk::Display::default()
            .map(|d| {
                d.monitors()
                    .iter::<gdk::Monitor>()
                    .filter_map(Result::ok)
                    .collect()
            })
            .unwrap_or_default();
        self.cc_sync_bars(&monitors);
    }

    /// Opens a bar on every screen in `current` that has none (a screen
    /// whose name isn't known yet gets one when it is), closes the bars
    /// whose screen went, and closes them all when no bar shows. Then every
    /// bar gets the text and the keyboard mode of the state.
    pub(super) fn cc_sync_bars(self: &Rc<Self>, current: &[gdk::Monitor]) {
        let view = self.cc.borrow().view().clone();
        self.unnamed.borrow_mut().retain(|m| current.contains(m));
        if !view.bar {
            // The pill goes back up the way it came (exit, then close).
            let bars: Vec<gtk4::Window> = self
                .open
                .borrow()
                .iter()
                .filter(|o| o.surface == Surface::ComputerControlBar)
                .map(|o| o.window.clone())
                .collect();
            for w in bars {
                // Shown again within the exit: it stays.
                let host = Rc::downgrade(self);
                self.close_with_exit_unless(&w, move || {
                    host.upgrade().is_some_and(|h| h.cc.borrow().view().bar)
                });
            }
            return;
        }
        let gone: Vec<gtk4::Window> = self
            .open
            .borrow()
            .iter()
            .filter(|o| o.surface == Surface::ComputerControlBar)
            .filter(|o| !layer::layer_monitor(&o.window).is_some_and(|m| current.contains(&m)))
            .map(|o| o.window.clone())
            .collect();
        for w in gone {
            w.close();
        }
        for monitor in current {
            let has_bar = self.open.borrow().iter().any(|o| {
                o.surface == Surface::ComputerControlBar
                    && layer::layer_monitor(&o.window).as_ref() == Some(monitor)
            });
            if has_bar {
                continue;
            }
            let Some(connector) = monitor.connector() else {
                self.cc_wait_for_name(monitor);
                continue;
            };
            let window = self.open_web(
                Surface::ComputerControlBar,
                &ccbar::spec(monitor),
                ccbar::SIZE,
                "",
            );
            ccbar::protect_window(&window, &connector);
        }
        if let Some(ev) = bar_event(&view) {
            self.emit_to(Surface::ComputerControlBar, &ev);
        }
        // Paused: the keyboard is the bar's alone (Esc stops the session).
        let mode = if keyboard_exclusive(&view) {
            KeyboardMode::Exclusive
        } else {
            KeyboardMode::None
        };
        for o in self
            .open
            .borrow()
            .iter()
            .filter(|o| o.surface == Surface::ComputerControlBar)
        {
            o.window.set_keyboard_mode(mode);
            if mode == KeyboardMode::Exclusive
                && let Some(v) = &o.view
            {
                v.grab_focus();
            }
        }
    }

    /// A screen that was just plugged in has no connector name yet: its bar
    /// opens when the name is known (the menu bar waits the same way).
    fn cc_wait_for_name(self: &Rc<Self>, monitor: &gdk::Monitor) {
        if self.unnamed.borrow().contains(monitor) {
            return;
        }
        self.unnamed.borrow_mut().push(monitor.clone());
        let host = Rc::downgrade(self);
        monitor.connect_connector_notify(move |m| {
            let Some(host) = host.upgrade() else { return };
            if host.unnamed.borrow().contains(m) && m.connector().is_some() {
                host.unnamed.borrow_mut().retain(|x| x != m);
                if let Some(display) = gdk::Display::default() {
                    host.sync_outputs(&display.monitors());
                }
            }
        });
    }

    /// A bar's page is ready: it gets what the bar says now.
    pub(super) fn cc_bar_ready(&self) {
        let ev = bar_event(self.cc.borrow().view());
        if let Some(ev) = ev {
            self.emit_to(Surface::ComputerControlBar, &ev);
        }
    }

    /// Where the bars are, for the guard: read from the windows, so a bar
    /// that moved is where it is.
    pub(super) fn cc_refresh_protected(&self) {
        for o in self
            .open
            .borrow()
            .iter()
            .filter(|o| o.surface == Surface::ComputerControlBar)
        {
            if let Some(c) = layer::layer_monitor(&o.window).and_then(|m| m.connector()) {
                ccbar::refresh_protected(&o.window, &c);
            }
        }
    }

    /// The events since the last call.
    pub fn cc_take_events(&self) -> Vec<String> {
        self.cc.borrow_mut().take_events()
    }

    /// A button on the bar was pressed. Nothing queues when no bar shows
    /// (a press from a bar that is already closing).
    pub fn cc_press(&self, what: BarPress) {
        let mut cc = self.cc.borrow_mut();
        if cc.view().bar {
            cc.on_bar_press(what);
        }
    }

    /// The bar's state, as the test hooks name it.
    #[cfg_attr(not(feature = "test-hooks"), allow(dead_code))]
    pub fn cc_state_name(&self) -> &'static str {
        self.cc.borrow().view().state.name()
    }

    #[cfg_attr(not(feature = "test-hooks"), allow(dead_code))]
    pub fn cc_calls(&self) -> u32 {
        self.cc_calls.get()
    }

    #[cfg_attr(not(feature = "test-hooks"), allow(dead_code))]
    pub fn cc_looking(&self) -> bool {
        self.cc.borrow().view().looking
    }

    /// Starts (or stops) asking about a share every [`SHARE_EVERY`]: only
    /// while a session or a look runs.
    fn cc_poll(self: &Rc<Self>, on: bool) {
        let mut timer = self.cc_poll_timer.borrow_mut();
        if !on {
            if let Some(id) = timer.take() {
                id.remove();
            }
            *self.cc_share.borrow_mut() = None;
            return;
        }
        if timer.is_some() {
            return;
        }
        self.cc_refresh_share();
        let host = Rc::downgrade(self);
        *timer = Some(glib::timeout_add_local(SHARE_EVERY, move || {
            match host.upgrade() {
                Some(host) => {
                    host.cc_refresh_share();
                    glib::ControlFlow::Continue
                }
                None => glib::ControlFlow::Break,
            }
        }));
    }

    fn cc_refresh_share(self: &Rc<Self>) {
        let host = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let shared = shared_now().await;
            if let Some(host) = host.upgrade()
                && host.cc_poll_timer.borrow().is_some()
            {
                *host.cc_share.borrow_mut() = Some((Instant::now(), shared));
            }
        });
    }

    /// `Guard()`: what computer control must check before it acts.
    pub async fn cc_guard(self: &Rc<Self>) -> Guard {
        let fresh = self
            .cc_share
            .borrow()
            .filter(|(at, _)| at.elapsed() < SHARE_FRESH)
            .map(|(_, shared)| shared);
        let shared = match fresh {
            Some(s) => s,
            None => {
                let s = shared_now().await;
                if self.cc_poll_timer.borrow().is_some() {
                    *self.cc_share.borrow_mut() = Some((Instant::now(), s));
                }
                s
            }
        };
        let snapshot = self.protected_snapshot();
        let system_prompt = secret_prompt::current().is_some_and(|w| w.is_mapped())
            || crate::native::prompt::current().is_some_and(|w| w.is_mapped())
            || self
                .windows
                .borrow()
                .all()
                .iter()
                .any(|w| POLKIT_APP_IDS.contains(&w.app_id.as_str()));
        Guard {
            locked: self.notifications.holding(HoldReason::Locked),
            shared,
            system_prompt,
            protected_focus: snapshot.protected_focus,
            protected: snapshot
                .rects
                .into_iter()
                .map(|p| (p.rect.x, p.rect.y, p.rect.w, p.rect.h, p.what))
                .collect(),
        }
    }
}
