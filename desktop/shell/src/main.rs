//! pikko-shell: the one host process that owns every Pikko shell surface.
//! Surfaces are created only when opened: at start, a wallpaper and a menu
//! bar on every screen and the dock on the main display (the screens are
//! set up as remembered in `~/.config/pikko/displays.json`).

mod app_unit;
mod assistant;
mod dbus_shell;
mod hc;
mod host;
mod native;
mod pap;
mod protect;
mod services;
mod surfaces;
// Shared with pikko-shellctl and pikko-safe (they include it by path); the
// home's Terminal button starts it too.
#[allow(dead_code)]
mod terminal;
#[cfg(feature = "test-hooks")]
mod test_hooks;
mod watchdog;
mod wl;

mod assets {
    include!(concat!(env!("OUT_DIR"), "/assets.rs"));
}

use std::cell::OnceCell;
use std::rc::Rc;

use gtk4::glib;
use gtk4::prelude::*;

/// The application id, which is also the shell's D-Bus name.
pub const APP_ID: &str = "org.pikkoos.Shell";

fn main() -> glib::ExitCode {
    // SAFETY: first thing in main, before GTK, WebKit or any other thread.
    unsafe { pikko_web_host::view::scrub_inspector_env() };
    let app = gtk4::Application::builder().application_id(APP_ID).build();
    let host: Rc<OnceCell<Rc<host::Host>>> = Rc::new(OnceCell::new());

    let h = host.clone();
    app.connect_startup(move |app| {
        let shell = match host::Host::new(app, assets::ASSETS) {
            Ok(shell) => shell,
            // pikko-web-host has logged why (an inspector variable is set).
            Err(_) => std::process::exit(1),
        };
        match app.dbus_connection() {
            Some(conn) => {
                if let Err(e) = dbus_shell::register(&shell, &conn) {
                    eprintln!("pikko-shell: org.pikkoos.Shell1 not registered: {e}");
                }
                if let Err(e) = services::computer_control::register(&shell, &conn) {
                    eprintln!("pikko-shell: ComputerControl1 not registered: {e}");
                }
                shell.start_notifications(&conn);
                shell.start_share_dot();
                // The lock screen's one question: how many are held back.
                if let Err(e) = services::lockinfo::register(&shell, &conn) {
                    eprintln!("pikko-shell: org.pikkoos.ShellLock1 not registered: {e}");
                }
            }
            None => eprintln!("pikko-shell: no D-Bus connection for org.pikkoos.Shell1"),
        }
        #[cfg(feature = "test-hooks")]
        match app.dbus_connection() {
            Some(conn) => {
                if let Err(e) = test_hooks::register(&shell, &conn) {
                    eprintln!("pikko-shell: test hooks not registered: {e}");
                }
            }
            None => eprintln!("pikko-shell: no D-Bus connection for the test hooks"),
        }
        // Test hooks only: PIKKO_TEST_NO_WALLPAPER=1 leaves the screens bare,
        // PIKKO_TEST_NO_MENUBAR=1 leaves them without a menu bar,
        // PIKKO_TEST_NO_DOCK=1 without the dock, PIKKO_TEST_NO_DISPLAYS=1
        // leaves their layout alone (no profiles, no first-plug card).
        #[cfg(feature = "test-hooks")]
        let (wallpapers, menubars, docks, displays, homes) = (
            std::env::var("PIKKO_TEST_NO_WALLPAPER").as_deref() != Ok("1"),
            std::env::var("PIKKO_TEST_NO_MENUBAR").as_deref() != Ok("1"),
            std::env::var("PIKKO_TEST_NO_DOCK").as_deref() != Ok("1"),
            std::env::var("PIKKO_TEST_NO_DISPLAYS").as_deref() != Ok("1"),
            // PIKKO_TEST_NO_HOME=1 leaves the conversation home out (the
            // old dock path, which the dock's session tests use).
            std::env::var("PIKKO_TEST_NO_HOME").as_deref() != Ok("1"),
        );
        // The conversation home is the session's desktop. The dock and the
        // desktop icons stay in the code but are not started with it.
        #[cfg(not(feature = "test-hooks"))]
        let (wallpapers, menubars, docks, displays, homes) = (true, true, false, true, true);
        // GNOME's accessibility settings, before any surface opens.
        shell.start_a11y();
        services::nm_agent::start();
        // Pikko's own polkit agent (password prompts for system changes).
        services::polkit_ui::start();
        // gnome-keyring's questions in Pikko's own card (replaces gcr-prompter).
        services::keyring_ui::start();
        // The lock manager: reconciles with logind at start, and logind's
        // Lock signal locks. (Notifications are held while LockedHint is
        // true; the notification server follows it itself.)
        services::lock::watch_logind();
        // A recording never goes on behind a locked screen: it stops when
        // the lock screen covers the session.
        {
            let host = Rc::downgrade(&shell);
            let (covered, changes) = services::lockmgr::subscribe_covered();
            glib::MainContext::default().spawn_local(async move {
                if covered && let Some(host) = host.upgrade() {
                    host.stop_recording_for_lock();
                }
                while let Ok(on) = changes.recv().await {
                    let Some(host) = host.upgrade() else { break };
                    if on {
                        host.stop_recording_for_lock();
                    }
                }
            });
        }
        shell.start_assistant();
        shell.start_privacy();
        shell.start_phone();
        // The Bin's 30-day rule: a purge pass now, then daily.
        shell.start_bin_purge();
        shell.start_menu_bar_state();
        shell.start_keyboard_layout();
        shell.start_background();
        shell.start_app_menus();
        shell.start_control_state();
        shell.arrange_screens(displays);
        shell.watch_outputs(wallpapers, menubars, docks, homes);
        // First-run (R18): its overlay on every screen until the steps
        // are over, then the tour's chip.
        shell.start_first_run();
        // The restart toast (while /run/reboot-required exists) and "Pikko
        // was updated" (this binary replaced on disk).
        shell.start_power_watch();
        shell.start_wayland_worker();
        shell.start_night_light_schedule();
        // Settings, Appearance: the colour scheme follows `scheme-mode`.
        if let Some(driver) = services::scheme::Driver::new(services::clock::system_clock()) {
            Rc::new(driver).start();
        }
        // Settings, Language & region: fcitx5 runs while an input method is chosen.
        if let Some(driver) = services::ime::Driver::new() {
            Rc::new(driver).start();
        }
        services::orca::start();
        services::osk::start();
        services::screensaver::start();
        services::sleepgate::start();
        shell.start_lid_watch();
        // READY=1 for Type=notify, and the WatchdogSec= pings from this loop.
        watchdog::start();
        // The shell runs with no window open until something is opened.
        std::mem::forget(app.hold());
        let _ = h.set(shell);
    });
    app.connect_activate(|_| {});

    app.run_with_args::<&str>(&[])
}

#[cfg(test)]
mod tests {
    use super::assets::ASSETS;

    /// The Mac app's bar (dist/macbar) is the Mac app's alone: the Linux
    /// shell serves its own surfaces and never that page.
    #[test]
    fn macbar_is_not_embedded_in_the_linux_shell() {
        assert!(ASSETS.iter().any(|(key, _, _)| key.starts_with("cmdbar/")));
        let mac: Vec<&str> = ASSETS
            .iter()
            .map(|(key, _, _)| *key)
            .filter(|key| key.starts_with("macbar/"))
            .collect();
        assert!(mac.is_empty(), "{mac:?}");
    }
}
