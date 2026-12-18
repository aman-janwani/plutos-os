//! App windows through `zwlr_foreign_toplevel_manager_v1` (versions 1–3), a
//! privileged protocol labwc offers only on its real socket. Each handle
//! gets a per-session [`ToplevelId`]; [`ToplevelTracker`] turns the
//! protocol's double-buffered events into `New`/`Changed`/`Closed`.
//! Titles and app ids are passed on exactly as the app set them.

use std::collections::HashMap;

use pikko_bridge::WindowAction;
use pikko_shell_core::toplevel::{ToplevelEvent, ToplevelId, ToplevelTracker};
use pikko_wl_protocols::shell_control::client::pikko_shell_control_manager_v1::{
    self, Action, PikkoShellControlManagerV1,
};
use wayland_client::backend::ObjectId;
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_seat;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
    zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
};

use super::{State, WlCommand, WlEvent};

/// The open handles and what the tracker knows of them.
#[derive(Default)]
pub struct Windows {
    manager: Option<ZwlrForeignToplevelManagerV1>,
    /// Pikko's window placement (absent on stock labwc and on the apps'
    /// socket).
    control: Option<PikkoShellControlManagerV1>,
    tracker: ToplevelTracker,
    handles: HashMap<ToplevelId, ZwlrForeignToplevelHandleV1>,
    ids: HashMap<ObjectId, ToplevelId>,
    /// `output_enter`s for outputs whose name had not arrived yet.
    unnamed: Vec<(ToplevelId, ObjectId)>,
}

impl Windows {
    /// An output got its name: windows that entered it before then get it
    /// now (see `ToplevelTracker::output_named`).
    pub fn output_named(&mut self, output: &ObjectId, name: &str) -> Vec<ToplevelEvent> {
        let mut events = Vec::new();
        let mut i = 0;
        while i < self.unnamed.len() {
            if &self.unnamed[i].1 == output {
                let (id, _) = self.unnamed.remove(i);
                events.extend(self.tracker.output_named(id, name.to_owned()));
            } else {
                i += 1;
            }
        }
        events
    }

    /// An output went away before it was named: forget the waiting entries.
    pub fn output_gone(&mut self, output: &ObjectId) {
        self.unnamed.retain(|(_, o)| o != output);
    }

    /// Whether windows can be placed: the compositor offers placement and
    /// the window list to name windows with.
    pub fn can_place(&self) -> bool {
        self.control.is_some() && self.manager.is_some()
    }

    /// The manager finished: every handle is destroyed and forgotten, with
    /// `Closed` for each window reported.
    fn finish(&mut self) -> Vec<ToplevelEvent> {
        for (_, handle) in self.handles.drain() {
            handle.destroy();
        }
        self.ids.clear();
        self.unnamed.clear();
        self.manager = None;
        self.tracker.close_all()
    }

    /// Runs a command on its window's handle. Unknown ids (a window that
    /// closed meanwhile) are ignored; Activate needs the seat.
    pub fn command(&self, cmd: WlCommand, seat: Option<&wl_seat::WlSeat>) {
        let id = match &cmd {
            WlCommand::Activate(id)
            | WlCommand::Minimise(id)
            | WlCommand::Unminimise(id)
            | WlCommand::Maximise(id)
            | WlCommand::Unmaximise(id)
            | WlCommand::Close(id)
            | WlCommand::Action(id, _) => *id,
            WlCommand::NightLight(_)
            | WlCommand::ClipPin(..)
            | WlCommand::ClipCopy(_)
            | WlCommand::CopyText(_)
            | WlCommand::ApplyLayout(_)
            | WlCommand::IdleTimeout(_)
            | WlCommand::IdleWatch { .. }
            | WlCommand::ScreenPower(_)
            | WlCommand::PapRights(_) => return,
        };
        let Some(handle) = self.handles.get(&id) else {
            return;
        };
        match cmd {
            WlCommand::Activate(_) => match seat {
                Some(seat) => handle.activate(seat),
                None => eprintln!("pikko-shell: no seat to activate a window with"),
            },
            WlCommand::Minimise(_) => handle.set_minimized(),
            WlCommand::Unminimise(_) => handle.unset_minimized(),
            WlCommand::Maximise(_) => handle.set_maximized(),
            WlCommand::Unmaximise(_) => handle.unset_maximized(),
            WlCommand::Close(_) => handle.close(),
            WlCommand::Action(_, action) => {
                // A window that closed meanwhile is no error: the
                // compositor ignores a closed handle.
                if let (Some(control), Some(action)) = (&self.control, place_number(action)) {
                    control.window_action(handle, action);
                }
            }
            WlCommand::NightLight(_)
            | WlCommand::ClipPin(..)
            | WlCommand::ClipCopy(_)
            | WlCommand::CopyText(_)
            | WlCommand::ApplyLayout(_)
            | WlCommand::IdleTimeout(_)
            | WlCommand::IdleWatch { .. }
            | WlCommand::ScreenPower(_)
            | WlCommand::PapRights(_) => {}
        }
    }
}

/// The protocol's action for a placement (`None` for the window actions
/// that are not placements).
fn place_number(action: WindowAction) -> Option<Action> {
    match action {
        WindowAction::SnapLeftHalf => Some(Action::SnapLeft),
        WindowAction::SnapRightHalf => Some(Action::SnapRight),
        WindowAction::ThirdLeft => Some(Action::ThirdLeft),
        WindowAction::ThirdMiddle => Some(Action::ThirdMiddle),
        WindowAction::ThirdRight => Some(Action::ThirdRight),
        WindowAction::Centre => Some(Action::Centre),
        WindowAction::NextScreen => Some(Action::NextOutput),
        WindowAction::Activate
        | WindowAction::Minimise
        | WindowAction::Maximise
        | WindowAction::Close => None,
    }
}

/// Binds Pikko's window placement when the compositor offers it (labwc on
/// its trusted socket, built with patch 0007). Stock labwc does not: the
/// command bar then hides the placement actions.
pub(super) fn bind_control(state: &mut State, globals: &GlobalList, qh: &QueueHandle<State>) {
    if let Ok(control) = globals.bind::<PikkoShellControlManagerV1, _, _>(qh, 1..=1, ()) {
        state.toplevels.control = Some(control);
    }
}

impl Dispatch<PikkoShellControlManagerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &PikkoShellControlManagerV1,
        _: pikko_shell_control_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

/// Binds the manager, or logs why there are no windows (the compositor
/// does not offer it: an apps' socket, or not a wlroots compositor).
pub(super) fn bind(state: &mut State, globals: &GlobalList, qh: &QueueHandle<State>) {
    match globals.bind::<ZwlrForeignToplevelManagerV1, _, _>(qh, 1..=3, ()) {
        Ok(manager) => state.toplevels.manager = Some(manager),
        Err(e) => eprintln!(
            "pikko-shell: no zwlr_foreign_toplevel_manager_v1 ({e}); is this the apps' socket? Windows are not tracked."
        ),
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrForeignToplevelManagerV1,
        event: zwlr_foreign_toplevel_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } => {
                let w = &mut state.toplevels;
                let id = w.tracker.add();
                w.ids.insert(toplevel.id(), id);
                w.handles.insert(id, toplevel);
            }
            zwlr_foreign_toplevel_manager_v1::Event::Finished => {
                eprintln!("pikko-shell: the compositor stopped reporting windows");
                for ev in state.toplevels.finish() {
                    state.emit(WlEvent::Toplevel(ev));
                }
            }
            _ => {}
        }
    }

    event_created_child!(State, ZwlrForeignToplevelManagerV1, [
        zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        handle: &ZwlrForeignToplevelHandleV1,
        event: zwlr_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_foreign_toplevel_handle_v1::Event;
        let Some(&id) = state.toplevels.ids.get(&handle.id()) else {
            return;
        };
        let out = match event {
            Event::Title { title } => {
                state.toplevels.tracker.title(id, title);
                None
            }
            Event::AppId { app_id } => {
                state.toplevels.tracker.app_id(id, app_id);
                None
            }
            Event::State { state: raw } => {
                state.toplevels.tracker.state(id, &raw);
                None
            }
            Event::OutputEnter { output } => {
                match state.output_name(&output) {
                    Some(name) => state.toplevels.tracker.output_enter(id, name),
                    None => state.toplevels.unnamed.push((id, output.id())),
                }
                None
            }
            Event::OutputLeave { output } => {
                match state.output_name(&output) {
                    Some(name) => state.toplevels.tracker.output_leave(id, &name),
                    None => {
                        let key = (id, output.id());
                        state.toplevels.unnamed.retain(|e| *e != key);
                    }
                }
                None
            }
            Event::Done => state.toplevels.tracker.done(id),
            Event::Closed => {
                let w = &mut state.toplevels;
                w.ids.remove(&handle.id());
                w.handles.remove(&id);
                w.unnamed.retain(|(x, _)| *x != id);
                handle.destroy();
                w.tracker.closed(id)
            }
            _ => None,
        };
        if let Some(ev) = out {
            state.emit(WlEvent::Toplevel(ev));
        }
    }
}
