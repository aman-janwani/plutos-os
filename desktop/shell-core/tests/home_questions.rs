//! The menu bar's mark for a question the home asks while windows cover it
//! (#410).

use pikko_ipc::{Response, Where};
use pikko_shell_core::agent::AgentSignal;
use pikko_shell_core::dock::DockAgent;
use pikko_shell_core::home::covered_questions;
use pikko_shell_core::toplevel::Toplevel;
use uuid::Uuid;

fn window(id: u32, minimised: bool) -> Toplevel {
    Toplevel {
        id,
        app_id: "org.example.App".into(),
        title: "A window".into(),
        activated: true,
        minimised,
        maximised: true,
        fullscreen: false,
        outputs: vec![],
    }
}

fn approval(n: u128) -> Response {
    Response::NeedsApproval {
        id: Uuid::from_u128(n),
        summary: "Let Sample App work with Plutos?".into(),
        details: vec![],
        not_run: vec![],
        approve_label: None,
        place: Some(Where::Device),
    }
}

#[test]
fn the_mark_counts_questions_only_while_windows_cover_the_home() {
    let covering = [window(1, false)];
    assert_eq!(covered_questions(2, &covering, false), 2);
    // Nothing waits: no mark.
    assert_eq!(covered_questions(0, &covering, false), 0);
    // No window, or only minimised ones: the home is in sight.
    assert_eq!(covered_questions(2, &[], false), 0);
    assert_eq!(covered_questions(2, &[window(1, true)], false), 0);
    // The side panel is over the windows: the question is in sight.
    assert_eq!(covered_questions(2, &covering, true), 0);
}

#[test]
fn the_waiting_count_follows_questions_put_and_answered() {
    let mut agent = DockAgent::new();
    assert_eq!(agent.waiting(), 0);
    agent.on_signal(&AgentSignal::Event(approval(1)));
    agent.on_signal(&AgentSignal::Event(approval(2)));
    assert_eq!(agent.waiting(), 2);
    agent.approve(Uuid::from_u128(1)).unwrap();
    assert_eq!(agent.waiting(), 1);
    agent.decline(Uuid::from_u128(2)).unwrap();
    assert_eq!(agent.waiting(), 0);
}
