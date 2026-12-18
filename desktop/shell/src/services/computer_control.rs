//! `org.pikkoos.Shell.ComputerControl1` on the shell's session-bus name:
//! the bar, the events, the guard, `OpenApp` and the teach layer
//! (`TeachMarks`, `TeachHide`, `TeachShow`, PAP Task 31), for the input helper that
//! agentd starts and for nothing else.
//!
//! Every call is checked first: the bus says which process sent it
//! (`GetConnectionCredentials`), that process's executable file name must be
//! `pikko-input-helper` and its parent's `comm` must be `agentd`
//! ([`caller_ok`]). Anything else gets `AccessDenied`. Known limit (R27): a
//! same-user program that copies a binary under those names passes.
//!
//! The guard reads three things the shell knows: logind's `LockedHint`
//! (through the notification hold the lock already sets), whether anything
//! else is sharing the screen (`pw-dump`, fixed arguments, run every 2 s only
//! while a session or a look runs), and the protected-surface registry.

use std::ffi::OsStr;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{gio, glib};
use pikko_shell_core::cc::{
    ERROR_DENIED, ERROR_FAILED, INTERFACE, PATH, XML, caller_ok, resolve_app, share_probe,
};

use crate::host::Host;
use crate::services::apps;

/// A `pw-dump` that takes longer than this is killed and counts as no share.
const PW_DUMP_TIMEOUT: Duration = Duration::from_secs(3);
/// Larger output than this is not read.
const PW_DUMP_MAX: usize = 8 * 1024 * 1024;

/// Windows of the polkit prompt SP1 starts (`lxpolkit`, and the id Pikko's
/// own prompt will use); one of them being open is a system prompt.
pub const POLKIT_APP_IDS: [&str; 2] = ["lxpolkit", "org.pikkoos.polkit"];

pub fn register(
    host: &Rc<Host>,
    conn: &gio::DBusConnection,
) -> Result<gio::RegistrationId, glib::Error> {
    let node = gio::DBusNodeInfo::for_xml(XML)?;
    let iface = node
        .lookup_interface(INTERFACE)
        .expect("the interface is in XML");
    let host: Weak<Host> = Rc::downgrade(host);
    conn.register_object(PATH, &iface)
        .method_call(move |conn, sender, _, _, method, params, invocation| {
            let host = host.clone();
            let conn = conn.clone();
            let sender = sender.map(str::to_owned);
            let method = method.to_owned();
            glib::MainContext::default().spawn_local(async move {
                let allowed = match sender.as_deref() {
                    Some(s) => caller_pid(&conn, s).await.is_some_and(pid_ok),
                    None => false,
                };
                if !allowed {
                    invocation.return_dbus_error(
                        ERROR_DENIED,
                        "Only Plutos's input helper may call this.",
                    );
                    return;
                }
                let Some(host) = host.upgrade() else {
                    invocation.return_dbus_error(ERROR_FAILED, "The shell is stopping.");
                    return;
                };
                host.cc_counted(&conn, sender.as_deref().unwrap_or_default());
                dispatch(&host, &method, &params, invocation).await;
            });
        })
        .build()
}

async fn dispatch(
    host: &Rc<Host>,
    method: &str,
    params: &glib::Variant,
    invocation: gio::DBusMethodInvocation,
) {
    match method {
        "Bar" => {
            let Some((state, text)) = params.get::<(String, String)>() else {
                invocation.return_dbus_error(ERROR_FAILED, "Bar takes a state and a text.");
                return;
            };
            match host.cc_bar(&state, &text) {
                Ok(()) => invocation.return_value(None),
                Err(e) => invocation.return_dbus_error(ERROR_FAILED, e.words()),
            }
        }
        "TakeEvents" => {
            let events = host.cc_take_events();
            invocation.return_value(Some(&(events,).to_variant()));
        }
        "Guard" => {
            let g = host.cc_guard().await;
            invocation.return_value(Some(
                &(
                    g.locked,
                    g.shared,
                    g.system_prompt,
                    g.protected_focus,
                    g.protected,
                )
                    .to_variant(),
            ));
        }
        "OpenApp" => {
            let Some((name,)) = params.get::<(String,)>() else {
                invocation.return_dbus_error(ERROR_FAILED, "OpenApp takes an app name.");
                return;
            };
            match open_app(&name).await {
                Ok(()) => invocation.return_value(None),
                Err(words) => invocation.return_dbus_error(ERROR_FAILED, &words),
            }
        }
        "TeachMarks" => {
            let Some((json,)) = params.get::<(String,)>() else {
                invocation.return_dbus_error(ERROR_FAILED, "TeachMarks takes the marks as JSON.");
                return;
            };
            match pikko_shell_core::teach::parse(&json) {
                Ok(marks) => match host.teach_marks(marks) {
                    Ok(()) => invocation.return_value(None),
                    Err(e) => invocation.return_dbus_error(ERROR_FAILED, &e.words()),
                },
                Err(e) => invocation.return_dbus_error(ERROR_FAILED, &e.words()),
            }
        }
        // Hides the teach layer for one picture; the answer is until when.
        "TeachHide" => {
            let until = host.teach_hide();
            invocation.return_value(Some(&(until,).to_variant()));
        }
        // The picture is taken: the hidden marks come back now.
        "TeachShow" => {
            let Some((until,)) = params.get::<(u64,)>() else {
                invocation.return_dbus_error(ERROR_FAILED, "TeachShow takes the hide's time.");
                return;
            };
            host.teach_show(until);
            invocation.return_value(None);
        }
        _ => invocation.return_dbus_error(
            "org.freedesktop.DBus.Error.UnknownMethod",
            &format!("no method {method}"),
        ),
    }
}

/// Starts the installed app called `name`.
async fn open_app(name: &str) -> Result<(), String> {
    let id = resolve_app(name, &apps::list())?;
    apps::launch(&id).await.map_err(|e| e.words().to_owned())
}

/// The process on the other end of `sender`, from the bus.
pub(crate) async fn caller_pid(conn: &gio::DBusConnection, sender: &str) -> Option<u32> {
    let reply = conn
        .call_future(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "GetConnectionCredentials",
            Some(&(sender,).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            5000,
        )
        .await
        .ok()?;
    let creds = reply.try_child_value(0)?;
    glib::VariantDict::new(Some(&creds))
        .lookup::<u32>("ProcessID")
        .ok()
        .flatten()
}

/// `pid` is the input helper and its parent is agentd.
fn pid_ok(pid: u32) -> bool {
    let Some(exe) = std::fs::read_link(format!("/proc/{pid}/exe")).ok() else {
        return false;
    };
    let exe_name = exe
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let Some(ppid) = parent_pid(pid) else {
        return false;
    };
    let comm = std::fs::read_to_string(format!("/proc/{ppid}/comm")).unwrap_or_default();
    caller_ok(&exe_name, comm.trim_end_matches('\n'))
}

/// The `PPid:` line of `/proc/<pid>/status`.
fn parent_pid(pid: u32) -> Option<u32> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    status
        .lines()
        .find_map(|l| l.strip_prefix("PPid:"))
        .and_then(|v| v.trim().parse().ok())
}

/// Whether anything but Pikko is sharing the screen or a camera now.
/// Best effort: no `pw-dump`, a slow one or unreadable output says no.
pub async fn shared_now() -> bool {
    match pw_dump().await {
        Some(json) => share_probe(&json, std::process::id()),
        None => false,
    }
}

/// Whether a program other than Pikko is sharing the screen now (the menu
/// bar's `Shared` dot). Best effort, like [`shared_now`].
pub async fn screen_shared_now() -> bool {
    match pw_dump().await {
        Some(json) => pikko_shell_core::sharing::is_shared(&json),
        None => false,
    }
}

/// Test hooks only: `PIKKO_PW_DUMP` names a file read in place of `pw-dump`.
#[cfg(feature = "test-hooks")]
fn pw_dump_fixture() -> Option<std::path::PathBuf> {
    std::env::var_os("PIKKO_PW_DUMP").map(Into::into)
}

#[cfg(not(feature = "test-hooks"))]
fn pw_dump_fixture() -> Option<std::path::PathBuf> {
    None
}

async fn pw_dump() -> Option<String> {
    if let Some(path) = pw_dump_fixture() {
        return std::fs::read_to_string(path).ok();
    }
    let proc = match gio::Subprocess::newv(
        &[OsStr::new("pw-dump")],
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
    ) {
        Ok(p) => p,
        Err(e) => {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Ordering::Relaxed) {
                eprintln!("pikko-shell: pw-dump can't run ({e}); sharing can't be checked");
            }
            return None;
        }
    };
    match glib::future_with_timeout(
        PW_DUMP_TIMEOUT,
        proc.communicate_utf8_future(None::<String>),
    )
    .await
    {
        Ok(Ok((Some(out), _))) if out.len() <= PW_DUMP_MAX => Some(out.to_string()),
        Ok(_) => None,
        Err(_) => {
            proc.force_exit();
            None
        }
    }
}
