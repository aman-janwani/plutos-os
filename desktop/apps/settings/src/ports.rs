//! The ports Settings' pages talk to the system through. Each page's task
//! adds its trait here and a field to [`crate::Ports`]; production gets a real
//! implementation of each (D-Bus, gsettings, files) and a unit test gets a
//! fake, so no page's logic needs a bus or a screen.

use pikko_shell_core::outputs::Head;
use pikko_syscore::canned::CannedAsk;

/// The desktop shell (`org.pikkoos.Shell1`).
pub trait ShellPort {
    /// Asks the dock to send the assistant one of the fixed asks, as if the
    /// person had typed it. Only the ask's wire name travels; the shell
    /// accepts nothing outside the closed list.
    fn canned_ask(&self, kind: CannedAsk) -> Result<(), String>;

    /// The screens connected now (`Shell1.Heads()`): the only way Settings
    /// learns what is plugged in, since it never talks to Wayland.
    fn heads(&self) -> Result<Vec<Head>, String>;

    /// Tells the shell `displays.json` changed (`Shell1.ReapplyDisplays()`,
    /// no arguments): it reads the file again, checks it and applies it.
    fn reapply_displays(&self) -> Result<(), String>;

    /// Sets one app's rights for Plutos (`Shell1.SetRights(app_id, rights)`,
    /// a bitmask of the PAP rights). The shell saves them in
    /// `pap-rights.toml`, the file's only writer, and gives them to the app
    /// at once. Errors are the shell's plain words.
    fn set_rights(&self, app_id: &str, rights: u8) -> Result<(), String>;
}
