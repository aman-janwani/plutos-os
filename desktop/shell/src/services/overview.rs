//! The overview's window sorting: asks agentd's on-device model to group the
//! open windows, and falls back to grouping by app. Nothing is sent unless
//! the user turned sorting on and the daemon says it has a local model
//! (`local_model`), and only window ids, app names and cleaned titles go.

use pikko_ipc::{Request, Response, WindowBrief, WindowGroup};
use pikko_shell_core::agent::AgentClient;
use pikko_syscore::spaces::{SpaceAction, SpaceBackend, group_by_app, validate_groups};
use pikko_syscore::text::clean_label;

use crate::wl::WlCommand;

pub const SORT_FAILED_NOTE: &str = "I couldn't sort just now, so I grouped by app.";
/// Titles come cut already (`nevershow::sort_title`), their end kept: it
/// says whether a window is private, which agentd checks. This never cuts
/// them again.
const TITLE_MAX: usize = pikko_shell_core::nevershow::SORT_TITLE_MAX;
const LOCAL_MODEL: &str = "local_model";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sorted {
    pub groups: Vec<WindowGroup>,
    pub note: Option<String>,
}

pub async fn sort_windows(
    client: &AgentClient,
    windows: &[WindowBrief],
    window_sort_on: bool,
    features: &[String],
) -> Sorted {
    if !window_sort_on || !features.iter().any(|f| f == LOCAL_MODEL) {
        return Sorted {
            groups: group_by_app(windows),
            note: None,
        };
    }
    let brief: Vec<WindowBrief> = windows
        .iter()
        .map(|w| WindowBrief {
            id: w.id,
            app: clean_label(&w.app, 40),
            title: clean_label(&w.title, TITLE_MAX),
        })
        .collect();
    match client.call(Request::GroupWindows { windows: brief }).await {
        Ok(Response::WindowGroups(groups)) => match validate_groups(windows, groups) {
            Some(groups) => Sorted { groups, note: None },
            None => fallback(windows),
        },
        _ => fallback(windows),
    }
}

fn fallback(windows: &[WindowBrief]) -> Sorted {
    Sorted {
        groups: group_by_app(windows),
        note: Some(SORT_FAILED_NOTE.into()),
    }
}

/// Sends space actions to the compositor through the shell's window command.
pub struct WlBackend<F: Fn(WlCommand)> {
    pub send: F,
}

impl<F: Fn(WlCommand)> SpaceBackend for WlBackend<F> {
    fn apply(&self, actions: &[SpaceAction]) {
        for a in actions {
            let cmd = match *a {
                SpaceAction::Unminimise(w) => u32::try_from(w).ok().map(WlCommand::Unminimise),
                SpaceAction::Activate(w) => u32::try_from(w).ok().map(WlCommand::Activate),
                SpaceAction::Minimise(w) => u32::try_from(w).ok().map(WlCommand::Minimise),
            };
            if let Some(cmd) = cmd {
                (self.send)(cmd);
            }
        }
    }
}
