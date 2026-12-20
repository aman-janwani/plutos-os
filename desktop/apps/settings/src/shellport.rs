//! The production [`ShellPort`]: `org.pikkoos.Shell1` on the session bus.
//!
//! Every call is one fixed method with a closed argument and a 2 second
//! timeout, and never starts the shell: a missing or stuck shell becomes the
//! plain sentence [`UNREACHABLE`], never a hang or a technical message.

use gio::glib::prelude::ToVariant;
use pikko_shell_core::outputs::{Head, heads_from_json};
use pikko_shell_core::pap_rights::{
    BAD_APP, DAMAGED, NEVER_SHOWN, NEVER_SHOWN_SITE, NOT_READY, SETTINGS_ONLY, STOP_FIRST,
};
use pikko_shell_core::shellctl::{
    BUS_NAME, CANNED_ASK, HEADS, INTERFACE, PATH, REAPPLY_DISPLAYS, SET_RIGHTS,
};
use pikko_syscore::canned::CannedAsk;

use crate::ports::ShellPort;

/// How long the shell has to answer.
pub const TIMEOUT_MS: i32 = 2000;

/// What the person sees when the shell is not there, or does not answer.
pub const UNREACHABLE: &str = "I couldn't reach the desktop just now.";

/// A canned ask as the shell expects it on the wire (`free-up-space`, …):
/// the only thing a `CannedAsk` call carries.
pub fn wire_name(kind: CannedAsk) -> String {
    match serde_json::to_value(kind) {
        Ok(serde_json::Value::String(s)) => s,
        // The type is a closed list of unit variants; this cannot happen.
        _ => String::new(),
    }
}

/// The shell's words for a refused `SetRights`, when the error's message
/// ends with one of its known answers; anything else (no shell, a timeout)
/// is [`UNREACHABLE`]. Nothing else of a D-Bus error is shown.
pub fn set_rights_words(message: &str) -> String {
    [
        NEVER_SHOWN,
        NEVER_SHOWN_SITE,
        DAMAGED,
        BAD_APP,
        SETTINGS_ONLY,
        NOT_READY,
        STOP_FIRST,
    ]
    .iter()
    .find(|w| message.ends_with(**w))
    .map_or_else(|| UNREACHABLE.to_owned(), |w| (*w).to_owned())
}

pub struct ZbusShell;

impl ZbusShell {
    pub fn new() -> ZbusShell {
        ZbusShell
    }
}

impl Default for ZbusShell {
    fn default() -> Self {
        Self::new()
    }
}

impl ZbusShell {
    /// One fixed method of `Shell1`, with the arguments given (never free
    /// text of the page's), answered within [`TIMEOUT_MS`].
    fn call(
        &self,
        method: &str,
        params: Option<&gio::glib::Variant>,
    ) -> Result<gio::glib::Variant, String> {
        let unreachable = |why: gio::glib::Error| {
            // For whoever debugs it; never shown, and holds no user text.
            gio::glib::g_debug!("pikko-settings", "Shell1.{method}: {why}");
            UNREACHABLE.to_owned()
        };
        let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
            .map_err(unreachable)?;
        conn.call_sync(
            Some(BUS_NAME),
            PATH,
            INTERFACE,
            method,
            params,
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            TIMEOUT_MS,
            gio::Cancellable::NONE,
        )
        .map_err(unreachable)
    }
}

impl ShellPort for ZbusShell {
    fn canned_ask(&self, kind: CannedAsk) -> Result<(), String> {
        let unreachable = |why: gio::glib::Error| {
            // For whoever debugs it; never shown, and holds no user text.
            gio::glib::g_debug!("pikko-settings", "Shell1.{CANNED_ASK}: {why}");
            UNREACHABLE.to_owned()
        };
        let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
            .map_err(unreachable)?;
        conn.call_sync(
            Some(BUS_NAME),
            PATH,
            INTERFACE,
            CANNED_ASK,
            Some(&(wire_name(kind),).to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            TIMEOUT_MS,
            gio::Cancellable::NONE,
        )
        .map(|_| ())
        .map_err(unreachable)
    }

    fn heads(&self) -> Result<Vec<Head>, String> {
        let reply = self.call(HEADS, None)?;
        let (json,) = reply
            .get::<(String,)>()
            .ok_or_else(|| UNREACHABLE.to_owned())?;
        heads_from_json(&json).ok_or_else(|| UNREACHABLE.to_owned())
    }

    fn reapply_displays(&self) -> Result<(), String> {
        self.call(REAPPLY_DISPLAYS, None).map(|_| ())
    }

    fn set_rights(&self, app_id: &str, rights: u8) -> Result<(), String> {
        let refused = |why: gio::glib::Error| {
            // For whoever debugs it; never shown, and holds no user text.
            gio::glib::g_debug!("pikko-settings", "Shell1.{SET_RIGHTS}: {why}");
            set_rights_words(why.message())
        };
        let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
            .map_err(|_| UNREACHABLE.to_owned())?;
        conn.call_sync(
            Some(BUS_NAME),
            PATH,
            INTERFACE,
            SET_RIGHTS,
            Some(&(app_id.to_owned(), rights).to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            TIMEOUT_MS,
            gio::Cancellable::NONE,
        )
        .map(|_| ())
        .map_err(refused)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_rights_shows_only_the_shells_known_words() {
        let remote = |w: &str| format!("GDBus.Error:org.freedesktop.DBus.Error.Failed: {w}");
        for w in [NEVER_SHOWN, DAMAGED, BAD_APP, NOT_READY, STOP_FIRST] {
            assert_eq!(set_rights_words(&remote(w)), w);
        }
        assert_eq!(
            set_rights_words(&format!(
                "GDBus.Error:org.freedesktop.DBus.Error.AccessDenied: {SETTINGS_ONLY}"
            )),
            SETTINGS_ONLY
        );
        for other in [
            "GDBus.Error:org.freedesktop.DBus.Error.ServiceUnknown: The name is not activatable",
            "Timeout was reached",
            "",
        ] {
            assert_eq!(set_rights_words(other), UNREACHABLE, "{other}");
        }
    }
}
