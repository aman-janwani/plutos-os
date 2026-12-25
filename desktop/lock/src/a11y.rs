//! What the lock page is told of the person's settings, as the shell tells
//! its pages: with Settings' "Reduce motion" on, or GNOME's animations off,
//! nothing on it moves and the planet is simply there. WebKit's own
//! `prefers-reduced-motion` didn't follow them in the rig: with animations off
//! the planet still rose. The text scale is WebKit's (the program's
//! `page_scale`), so the page's own stays 1; high contrast stays the shell's.

use gio::prelude::*;
use pikko_bridge::{Event, TextScale};
use pikko_shell_core::a11y::{ANIMATIONS_KEY, REDUCED_MOTION_KEY};

/// `schema`, when it is installed: GSettings ends the process over a schema
/// that is missing.
pub fn installed(schema: &str) -> Option<gio::Settings> {
    gio::SettingsSchemaSource::default()?.lookup(schema, true)?;
    Some(gio::Settings::new(schema))
}

/// The page's `a11y` event, from GNOME's accessibility settings (`a11y`,
/// `org.gnome.desktop.a11y.interface`) and its interface settings (`iface`,
/// `org.gnome.desktop.interface`). A schema or key that isn't there keeps
/// its default.
pub fn page_a11y(a11y: Option<&gio::Settings>, iface: Option<&gio::Settings>) -> Event {
    let on = |s: Option<&gio::Settings>, key: &str| {
        let s = s?;
        let known = s.settings_schema().is_some_and(|k| k.has_key(key));
        known.then(|| s.boolean(key))
    };
    Event::A11y {
        high_contrast: false,
        reduce_motion: on(iface, ANIMATIONS_KEY) == Some(false)
            || on(a11y, REDUCED_MOTION_KEY) == Some(true),
        text_scale: TextScale::new(1.0),
    }
}
