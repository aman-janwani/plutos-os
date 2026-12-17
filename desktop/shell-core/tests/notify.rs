//! The notification store: banners (at most three, the rest queue),
//! history grouped by app, holds, timeouts, close reasons, and outside
//! text kept as plain, bounded text.

use std::time::{Duration, Instant};

use pikko_bridge::{Event, NotificationAction, NotificationView};
use pikko_shell_core::notify::{
    BODY_LINES, BODY_MAX, CloseReason, DEFAULT_TIMEOUT, HISTORY_CAP, HoldReason, Incoming,
    MAX_BANNERS, NotificationStore, SUMMARY_MAX, banners_event, history_event,
};

fn note(app: &str, summary: &str) -> Incoming {
    Incoming {
        app_name: app.to_owned(),
        summary: summary.to_owned(),
        body: String::new(),
        actions: Vec::new(),
        expire_timeout: -1,
        replaces_id: 0,
        desktop_entry: None,
        critical: false,
    }
}

fn summaries(store: &NotificationStore) -> Vec<String> {
    store.banners().into_iter().map(|s| s.summary).collect()
}

fn history_summaries(store: &NotificationStore) -> Vec<(String, Vec<String>)> {
    store
        .history()
        .into_iter()
        .map(|(app, items)| (app, items.into_iter().map(|s| s.summary).collect()))
        .collect()
}

#[test]
fn fourth_banner_queues() {
    let t0 = Instant::now();
    let mut s = NotificationStore::default();
    assert_eq!(MAX_BANNERS, 3);
    let ids: Vec<u32> = (1..=4)
        .map(|i| s.notify(note("Files", &format!("n{i}")), t0))
        .collect();
    assert_eq!(summaries(&s), ["n1", "n2", "n3"], "oldest first, at most 3");
    assert_eq!(s.queued(), 1);
    // All four are in history, on screen or not.
    assert_eq!(
        history_summaries(&s),
        [(
            "Files".to_owned(),
            vec!["n4".into(), "n3".into(), "n2".into(), "n1".into()]
        )]
    );
    // The first one goes: the queued one takes its place, last.
    s.close(ids[0], CloseReason::Dismissed);
    assert_eq!(summaries(&s), ["n2", "n3", "n4"]);
    assert_eq!(s.queued(), 0);
    // The queued banner's own timeout starts when it shows.
    let t1 = t0 + Duration::from_secs(3);
    let _ = s.tick(t1);
    let gone = s.tick(t0 + DEFAULT_TIMEOUT);
    assert!(
        gone.is_empty(),
        "a banner leaving to history isn't closed: {gone:?}"
    );
    assert_eq!(
        summaries(&s),
        ["n4"],
        "n2 and n3 left after 5 s; n4 shows on"
    );
    assert_eq!(s.next_deadline(), Some(t1 + DEFAULT_TIMEOUT));
    let _ = s.tick(t1 + DEFAULT_TIMEOUT);
    assert!(s.banners().is_empty());
    assert_eq!(s.next_deadline(), None);
}

#[test]
fn replaces_id_updates_in_place() {
    let t0 = Instant::now();
    let mut s = NotificationStore::default();
    let a = s.notify(note("Firefox", "Downloading"), t0);
    let b = s.notify(note("Files", "Copied"), t0);
    let mut update = note("Firefox", "Downloaded");
    update.body = "report.pdf".into();
    update.replaces_id = a;
    let t1 = t0 + Duration::from_secs(4);
    assert_eq!(s.notify(update, t1), a, "the same id comes back");
    let banners = s.banners();
    assert_eq!(banners.len(), 2, "replaced, not added");
    assert_eq!(
        (
            banners[0].id,
            banners[0].summary.as_str(),
            banners[0].body.as_str()
        ),
        (a, "Downloaded", "report.pdf")
    );
    assert_eq!(banners[1].id, b);
    assert_eq!(s.history().iter().map(|(_, i)| i.len()).sum::<usize>(), 2);
    // Its banner time starts again: at 5 s only "Copied" has left.
    let _ = s.tick(t0 + DEFAULT_TIMEOUT);
    assert_eq!(summaries(&s), ["Downloaded"]);
    // Replacing one that is only in history with the same words updates it
    // there, without a new banner (new words alert again: ruling P18,
    // replacing_a_history_only_notification_alerts_again_when_it_changed).
    let _ = s.tick(t1 + DEFAULT_TIMEOUT);
    let mut again = note("Files", "Copied");
    again.actions = vec![("open".into(), "Open".into())];
    again.replaces_id = b;
    assert_eq!(s.notify(again, t1 + DEFAULT_TIMEOUT), b);
    assert!(s.banners().is_empty());
    assert!(s.has_action(b, "open"), "updated in place");
    assert_eq!(
        history_summaries(&s),
        [
            ("Files".to_owned(), vec!["Copied".into()]),
            ("Firefox".to_owned(), vec!["Downloaded".into()])
        ],
        "in place: same groups, newest first by arrival"
    );
    // An id that isn't there is a new notification with a new id.
    let mut stale = note("Files", "Stale");
    stale.replaces_id = 999;
    let c = s.notify(stale, t1);
    assert!(c != 999 && c != a && c != b && c != 0, "{c}");
}

#[test]
fn focus_holds_banners_into_history() {
    let t0 = Instant::now();
    let mut s = NotificationStore::default();
    let shown = s.notify(note("Files", "Before"), t0);
    assert_eq!(s.held(), 0);
    s.set_hold(HoldReason::Focus, true);
    assert!(
        s.banners().is_empty(),
        "a hold takes banners off the screen"
    );
    assert_eq!(s.queued(), 0);
    let held = s.notify(note("Files", "During"), t0);
    assert!(s.banners().is_empty(), "held: history only");
    assert_eq!(s.held(), 1);
    assert_eq!(
        history_summaries(&s),
        [("Files".to_owned(), vec!["During".into(), "Before".into()])]
    );
    // Nothing is closed by a hold, and nothing shows when it ends.
    assert!(s.tick(t0 + Duration::from_secs(60)).is_empty());
    s.set_hold(HoldReason::Focus, false);
    assert!(s.banners().is_empty(), "held items stay in history");
    let after = s.notify(note("Files", "After"), t0);
    assert_eq!(summaries(&s), ["After"]);
    assert!(shown != held && held != after);
    assert_eq!(s.held(), 1);
}

/// Task 29: the restart toast waits while the screen is locked or
/// presenting, so the host asks which holds are on.
#[test]
fn which_holds_are_on() {
    let mut s = NotificationStore::default();
    for r in [
        HoldReason::Focus,
        HoldReason::Locked,
        HoldReason::Presenting,
        HoldReason::ComputerControl,
    ] {
        assert!(!s.holding(r), "{r:?}");
    }
    s.set_hold(HoldReason::Locked, true);
    s.set_hold(HoldReason::Focus, true);
    assert!(s.holding(HoldReason::Locked));
    assert!(s.holding(HoldReason::Focus));
    assert!(!s.holding(HoldReason::Presenting));
    s.set_hold(HoldReason::Locked, false);
    assert!(!s.holding(HoldReason::Locked));
    assert!(s.holding(HoldReason::Focus));
}

/// Every reason to hold banners back. A new one must be added here: the
/// match stops compiling until it is.
const REASONS: [HoldReason; 6] = [
    HoldReason::Focus,
    HoldReason::Locked,
    HoldReason::Presenting,
    HoldReason::ComputerControl,
    HoldReason::SlideShow,
    HoldReason::QuietHours,
];
const _: fn(HoldReason) = |r| match r {
    HoldReason::Focus
    | HoldReason::Locked
    | HoldReason::Presenting
    | HoldReason::ComputerControl
    | HoldReason::SlideShow
    | HoldReason::QuietHours => {}
};

#[test]
fn no_hold_turns_another_on_or_off() {
    for a in REASONS {
        for b in REASONS.into_iter().filter(|b| *b != a) {
            let mut s = NotificationStore::default();
            s.set_hold(a, true);
            assert!(!s.holding(b), "{a:?} on also turned {b:?} on");
            s.set_hold(b, true);
            s.set_hold(b, false);
            assert!(s.holding(a), "{b:?} off also turned {a:?} off");
        }
    }
}

/// The shell looks at quiet hours every 30 s and sets their hold only when it
/// differs from what the clock says (`services/notifications.rs`).
#[test]
fn focus_still_holds_after_the_shell_looks_at_quiet_hours() {
    let mut s = NotificationStore::default();
    s.set_hold(HoldReason::Focus, true);
    let quiet_hours_now = false;
    if s.holding(HoldReason::QuietHours) != quiet_hours_now {
        s.set_hold(HoldReason::QuietHours, quiet_hours_now);
    }
    s.notify(note("Mail", "New mail"), Instant::now());
    assert!(s.banners().is_empty(), "a banner showed while Focus is on");
}

#[test]
fn only_quiet_hours_let_a_critical_notification_show() {
    for r in REASONS {
        let mut s = NotificationStore::default();
        s.set_hold(r, true);
        let mut urgent = note("Files", "The disk is full");
        urgent.critical = true;
        s.notify(urgent, Instant::now());
        let shows = !s.banners().is_empty();
        assert_eq!(shows, r == HoldReason::QuietHours, "{r:?}");
    }
}

#[test]
fn locked_hold_same() {
    let t0 = Instant::now();
    let mut s = NotificationStore::default();
    s.set_hold(HoldReason::Locked, true);
    s.notify(note("Mail", "New mail"), t0);
    assert!(s.banners().is_empty());
    assert_eq!(s.held(), 1);
    // Holds add up: Focus off while still locked still holds.
    s.set_hold(HoldReason::Focus, true);
    s.set_hold(HoldReason::Focus, false);
    s.notify(note("Mail", "More mail"), t0);
    assert!(s.banners().is_empty());
    assert_eq!(s.held(), 2);
    s.set_hold(HoldReason::Locked, false);
    s.notify(note("Mail", "Unlocked"), t0);
    assert_eq!(summaries(&s), ["Unlocked"]);
    // Presenting and computer control hold the same way.
    for reason in [HoldReason::Presenting, HoldReason::ComputerControl] {
        s.set_hold(reason, true);
        s.notify(note("Mail", "Quiet"), t0);
        assert!(s.banners().is_empty(), "{reason:?}");
        s.set_hold(reason, false);
    }
    assert_eq!(s.held(), 4);
}

#[test]
fn timeout_zero_never_expires() {
    let t0 = Instant::now();
    let mut s = NotificationStore::default();
    let mut sticky = note("Updates", "Restart to finish");
    sticky.expire_timeout = 0;
    let id = s.notify(sticky, t0);
    let mut default = note("Files", "Copied");
    default.expire_timeout = -1;
    s.notify(default, t0);
    let gone = s.tick(t0 + Duration::from_secs(24 * 3600));
    assert!(gone.is_empty(), "{gone:?}");
    assert_eq!(
        summaries(&s),
        ["Restart to finish"],
        "-1 is the 5 s default; 0 stays"
    );
    assert_eq!(s.next_deadline(), None);
    s.close(id, CloseReason::Dismissed);
    assert!(s.banners().is_empty());
    // Any other negative value is the default too.
    let mut odd = note("Files", "Odd");
    odd.expire_timeout = -7;
    s.notify(odd, t0);
    let _ = s.tick(t0 + DEFAULT_TIMEOUT - Duration::from_millis(1));
    assert_eq!(summaries(&s), ["Odd"]);
    let _ = s.tick(t0 + DEFAULT_TIMEOUT);
    assert!(s.banners().is_empty());
}

#[test]
fn closed_reason_codes() {
    assert_eq!(CloseReason::Expired.code(), 1);
    assert_eq!(CloseReason::Dismissed.code(), 2);
    assert_eq!(CloseReason::ClosedByCall.code(), 3);
    assert_eq!(CloseReason::Undefined.code(), 4);

    let t0 = Instant::now();
    let mut s = NotificationStore::default();
    // The app's own timeout closes it as expired, out of history too.
    let mut brief = note("Sound", "Volume 40%");
    brief.expire_timeout = 1500;
    let expired = s.notify(brief, t0);
    let dismissed = s.notify(note("Files", "Copied"), t0);
    let called = s.notify(note("Mail", "Sent"), t0);
    s.close(dismissed, CloseReason::Dismissed);
    s.close(called, CloseReason::ClosedByCall);
    s.close(12345, CloseReason::ClosedByCall); // not there: nothing
    assert_eq!(
        s.tick(t0),
        [
            (dismissed, CloseReason::Dismissed),
            (called, CloseReason::ClosedByCall)
        ]
    );
    assert_eq!(s.tick(t0 + Duration::from_millis(1499)), []);
    assert_eq!(
        s.tick(t0 + Duration::from_millis(1500)),
        [(expired, CloseReason::Expired)]
    );
    assert!(s.history().is_empty(), "closed ones leave history");
    // Closing twice reports once.
    s.close(dismissed, CloseReason::Dismissed);
    assert_eq!(s.tick(t0 + Duration::from_secs(2)), []);
    // A held one with its own timeout still closes as expired.
    s.set_hold(HoldReason::Focus, true);
    let mut quiet = note("Sound", "Volume 50%");
    quiet.expire_timeout = 1000;
    let held = s.notify(quiet, t0);
    assert_eq!(
        s.tick(t0 + Duration::from_secs(1)),
        [(held, CloseReason::Expired)]
    );
}

#[test]
fn markup_and_img_in_body_stay_text_and_load_nothing() {
    let t0 = Instant::now();
    let mut s = NotificationStore::default();
    let hostile = "<b>x</b><img src=http://e/x>";
    let mut n = note("Mail", "<i>Hi</i> &amp; bye");
    n.body = hostile.to_owned();
    let id = s.notify(n, t0);
    let shown = &s.banners()[0];
    assert_eq!(shown.id, id);
    assert_eq!(shown.body, hostile, "kept verbatim, as text");
    assert_eq!(
        shown.summary, "<i>Hi</i> &amp; bye",
        "no entity or tag is interpreted"
    );

    let mut big = note("Spam", &"S".repeat(100 * 1024));
    big.body = "B".repeat(100 * 1024);
    s.notify(big, t0);
    let (_, items) = s
        .history()
        .into_iter()
        .find(|(app, _)| app == "Spam")
        .unwrap();
    assert_eq!(BODY_MAX, 1000);
    assert_eq!(SUMMARY_MAX, 200);
    assert_eq!(items[0].body.chars().count(), BODY_MAX);
    assert!(items[0].body.ends_with('…'));
    assert_eq!(items[0].summary.chars().count(), SUMMARY_MAX);
}

#[test]
fn control_characters_are_stripped() {
    let t0 = Instant::now();
    let mut s = NotificationStore::default();
    let mut n = note("Fi\u{7}les\u{202e}", "Done\u{0}\r\n\u{1b}[31mred\u{200f}");
    n.body = "line 1\r\nline 2\u{1b}\tend\u{2028}".into();
    n.actions = vec![
        ("default".into(), String::new()),
        ("open\u{1}key".into(), "Open\u{1b} \u{202e}folder".into()),
    ];
    n.desktop_entry = Some("org.gnome.Nautilus".into());
    s.notify(n, t0);
    let shown = s.banners().remove(0);
    assert_eq!(shown.app, "Files");
    assert_eq!(
        shown.summary, "Done [31mred",
        "line breaks in a summary become one space"
    );
    assert_eq!(
        shown.body, "line 1\nline 2 end",
        "a body keeps its line breaks, nothing else"
    );
    // Keys go back to the app exactly as it sent them; labels are made plain.
    assert_eq!(
        shown.actions,
        [
            ("default".to_owned(), String::new()),
            ("open\u{1}key".to_owned(), "Open folder".to_owned())
        ]
    );
    assert_eq!(shown.desktop_entry.as_deref(), Some("org.gnome.Nautilus"));

    // Odd desktop entries are dropped; no app name groups as "Unknown app".
    let mut odd = note("", "x");
    odd.desktop_entry = Some("../../etc/passwd".into());
    s.notify(odd, t0);
    let unknown = s.banners().remove(1);
    assert_eq!(unknown.app, "Unknown app");
    assert_eq!(unknown.desktop_entry, None);
}

#[test]
fn actions_are_bounded() {
    let t0 = Instant::now();
    let mut s = NotificationStore::default();
    let mut n = note("App", "Many");
    n.actions = (0..20)
        .map(|i| (format!("k{i}"), format!("Label {i}")))
        .collect();
    n.actions
        .insert(0, ("k".repeat(1000), "Too long a key".into()));
    s.notify(n, t0);
    let shown = s.banners().remove(0);
    assert_eq!(shown.actions.len(), 3, "{:?}", shown.actions);
    assert_eq!(
        shown.actions[0],
        ("k0".to_owned(), "Label 0".to_owned()),
        "a key too long is left out"
    );
    assert!(s.has_action(shown.id, "k1"));
    assert!(!s.has_action(shown.id, "k5"));
    assert!(!s.has_action(shown.id + 1, "k1"));
}

#[test]
fn history_grouped_by_app_newest_first() {
    let t0 = Instant::now();
    let mut s = NotificationStore::default();
    s.notify(note("Files", "f1"), t0);
    s.notify(note("Mail", "m1"), t0);
    s.notify(note("Files", "f2"), t0);
    s.notify(note("Calendar", "c1"), t0);
    s.notify(note("Mail", "m2"), t0);
    assert_eq!(
        history_summaries(&s),
        [
            ("Mail".to_owned(), vec!["m2".into(), "m1".into()]),
            ("Calendar".to_owned(), vec!["c1".into()]),
            ("Files".to_owned(), vec!["f2".into(), "f1".into()]),
        ]
    );
}

#[test]
fn history_capped_at_200_items() {
    let t0 = Instant::now();
    let mut s = NotificationStore::default();
    assert_eq!(HISTORY_CAP, 200);
    let first = s.notify(note("Spam", "0"), t0);
    for i in 1..=HISTORY_CAP {
        s.notify(note("Spam", &i.to_string()), t0);
    }
    let items = &s.history()[0].1;
    assert_eq!(items.len(), HISTORY_CAP);
    assert_eq!(items.first().unwrap().summary, "200");
    assert_eq!(items.last().unwrap().summary, "1");
    // The oldest one is gone, and its app is told.
    assert_eq!(s.tick(t0), [(first, CloseReason::Undefined)]);
    assert!(s.banners().iter().all(|b| b.id != first));
    assert!(s.banners().len() <= MAX_BANNERS);
}

#[test]
fn clear_all_empties_and_reports_dismissed() {
    let t0 = Instant::now();
    let mut s = NotificationStore::default();
    let ids: Vec<u32> = (0..5)
        .map(|i| s.notify(note("A", &i.to_string()), t0))
        .collect();
    s.set_hold(HoldReason::Focus, true);
    let held = s.notify(note("B", "held"), t0);
    s.clear_all();
    assert!(s.banners().is_empty());
    assert!(s.history().is_empty());
    assert_eq!(s.queued(), 0);
    assert_eq!(s.held(), 0);
    let mut closed = s.tick(t0);
    closed.sort();
    let mut want: Vec<(u32, CloseReason)> = ids
        .iter()
        .chain([&held])
        .map(|&id| (id, CloseReason::Dismissed))
        .collect();
    want.sort();
    assert_eq!(closed, want);
}

#[test]
fn ids_are_never_zero_and_not_reused_while_alive() {
    let t0 = Instant::now();
    let mut s = NotificationStore::default();
    let mut seen = std::collections::HashSet::new();
    for i in 0..50 {
        let id = s.notify(note("A", &i.to_string()), t0);
        assert_ne!(id, 0);
        assert!(seen.insert(id), "{id} reused");
    }
}

// ------------------------------------------------- Task 20 (ruling P18…)

/// Ruling P18: replacing a notification that is only in history shows its
/// banner again when what it says changed (a chat app reusing its id must
/// alert again); an update that says the same stays quiet. Holds and the
/// three-banner limit apply as for a new one.
#[test]
fn replacing_a_history_only_notification_alerts_again_when_it_changed() {
    let t0 = Instant::now();
    let mut s = NotificationStore::default();
    let a = s.notify(note("Chat", "Asha: hi"), t0);
    let t1 = t0 + DEFAULT_TIMEOUT;
    let _ = s.tick(t1);
    assert!(s.banners().is_empty(), "the banner left; history only now");

    // The same words: quiet.
    let mut same = note("Chat", "Asha: hi");
    same.replaces_id = a;
    assert_eq!(s.notify(same, t1), a);
    assert!(s.banners().is_empty(), "an unchanged update stays quiet");

    // New words: its banner shows again, same id, and leaves after 5 s.
    let mut changed = note("Chat", "Asha: are you there?");
    changed.replaces_id = a;
    assert_eq!(s.notify(changed, t1), a);
    assert_eq!(summaries(&s), ["Asha: are you there?"]);
    assert_eq!(s.banners()[0].id, a);
    assert_eq!(s.history().iter().map(|(_, i)| i.len()).sum::<usize>(), 1);
    assert_eq!(s.next_deadline(), Some(t1 + DEFAULT_TIMEOUT));
    assert!(s.tick(t1 + DEFAULT_TIMEOUT).is_empty());
    assert!(s.banners().is_empty());

    // A changed body alone counts too.
    let t2 = t1 + DEFAULT_TIMEOUT;
    let mut body = note("Chat", "Asha: are you there?");
    body.body = "2 new messages".into();
    body.replaces_id = a;
    s.notify(body, t2);
    assert_eq!(summaries(&s), ["Asha: are you there?"]);
    let _ = s.tick(t2 + DEFAULT_TIMEOUT);

    // While a hold is on it changes in history only.
    s.set_hold(HoldReason::Focus, true);
    let mut held = note("Chat", "Asha: hello?");
    held.replaces_id = a;
    s.notify(held, t2);
    assert!(s.banners().is_empty(), "held: no banner");
    assert_eq!(s.held(), 1, "it arrived again during a hold");
    s.set_hold(HoldReason::Focus, false);

    // With three banners up it waits in the queue.
    for i in 0..3 {
        s.notify(note("Files", &format!("f{i}")), t2);
    }
    let mut queued = note("Chat", "Asha: ping");
    queued.replaces_id = a;
    s.notify(queued, t2);
    assert_eq!(summaries(&s), ["f0", "f1", "f2"]);
    assert_eq!(s.queued(), 1);
}

/// A body keeps at most [`BODY_LINES`] lines: runs of blank lines become
/// one, and a longer body ends its last kept line with "…".
#[test]
fn a_body_is_clamped_to_eight_lines_and_blank_runs_collapse() {
    let t0 = Instant::now();
    let mut s = NotificationStore::default();
    assert_eq!(BODY_LINES, 8);
    let body = |text: &str| {
        let mut n = note("A", "x");
        n.body = text.to_owned();
        n
    };
    let mut store_body = |text: &str| {
        let id = s.notify(body(text), t0);
        let shown = s.history()[0]
            .1
            .iter()
            .find(|i| i.id == id)
            .unwrap()
            .clone();
        s.close(id, CloseReason::Dismissed);
        let _ = s.tick(t0);
        shown.body
    };
    assert_eq!(store_body("a\n\n\n\nb"), "a\n\nb");
    assert_eq!(
        store_body("a\n \n\t\n\r\n\nb"),
        "a\n\nb",
        "blank means only white space"
    );
    assert_eq!(
        store_body("a   \nb"),
        "a\nb",
        "white space at a line's end goes"
    );
    let twelve: Vec<String> = (1..=12).map(|i| i.to_string()).collect();
    assert_eq!(store_body(&twelve.join("\n")), "1\n2\n3\n4\n5\n6\n7\n8…");
    let eight: Vec<String> = (1..=8).map(|i| i.to_string()).collect();
    assert_eq!(
        store_body(&eight.join("\n")),
        eight.join("\n"),
        "eight lines fit"
    );
    // Blank runs collapse before counting: these are 8 lines.
    assert_eq!(
        store_body("1\n\n\n\n2\n\n\n3\n\n4\n5"),
        "1\n\n2\n\n3\n\n4\n5"
    );
    // Thousands of blank lines are one, and don't hide what follows.
    let spaced = format!("top{}bottom", "\n".repeat(5000));
    assert_eq!(store_body(&spaced), "top\n\nbottom");
}

/// Text followed only by white space past the limit is not cut: no "…".
#[test]
fn trailing_white_space_past_the_limit_adds_no_ellipsis() {
    let t0 = Instant::now();
    let mut s = NotificationStore::default();
    let mut n = note("A", &format!("hi{}", " ".repeat(SUMMARY_MAX * 3)));
    n.body = format!("short{}", " ".repeat(BODY_MAX * 3));
    s.notify(n, t0);
    let mut m = note("B", "x");
    m.body = format!("short{}", "\n".repeat(BODY_MAX * 3));
    s.notify(m, t0);
    let banners = s.banners();
    assert_eq!(banners[0].summary, "hi");
    assert_eq!(banners[0].body, "short");
    assert_eq!(banners[1].body, "short");
    // Real text past the limit still is cut.
    let mut long = note(
        "C",
        &format!("hi{}there{}", " ".repeat(SUMMARY_MAX * 3), "x".repeat(10)),
    );
    long.body = String::new();
    s.notify(long, t0);
    assert!(s.banners()[2].summary.ends_with('…'));
}

/// What the banners and the history panel get: plain text and the actions
/// the app sent with a label; `default` (a click on the notification
/// itself) is `clickable`, never a button.
#[test]
fn banner_and_history_events_carry_plain_views() {
    let t0 = Instant::now();
    let mut s = NotificationStore::default();
    let mut n = note("Mail", "New mail");
    n.body = "<b>x</b><img src=\"http://10.0.2.2/x\">".into();
    n.actions = vec![
        ("default".into(), "Open".into()),
        ("archive".into(), "Archive".into()),
        ("nolabel".into(), String::new()),
    ];
    let a = s.notify(n, t0);
    let b = s.notify(note("Files", "Copied"), t0);
    let mail = NotificationView {
        id: a,
        app: "Mail".into(),
        summary: "New mail".into(),
        body: "<b>x</b><img src=\"http://10.0.2.2/x\">".into(),
        actions: vec![NotificationAction {
            action: "archive".into(),
            label: "Archive".into(),
        }],
        clickable: true,
    };
    let files = NotificationView {
        id: b,
        app: "Files".into(),
        summary: "Copied".into(),
        body: String::new(),
        actions: vec![],
        clickable: false,
    };
    assert_eq!(
        banners_event(&s),
        Event::Banners(vec![mail.clone(), files.clone()])
    );
    let Event::History(groups) = history_event(&s) else {
        panic!("not a history event");
    };
    let groups: Vec<(String, Vec<NotificationView>)> = groups
        .into_iter()
        .map(|g| (g.app, g.notifications))
        .collect();
    assert_eq!(
        groups,
        [
            ("Files".to_owned(), vec![files]),
            ("Mail".to_owned(), vec![mail])
        ]
    );
    s.clear_all();
    assert_eq!(banners_event(&s), Event::Banners(vec![]));
    assert_eq!(history_event(&s), Event::History(vec![]));
}

#[test]
fn a_hold_can_be_asked_about() {
    let mut s = NotificationStore::default();
    assert!(!s.holding(HoldReason::Locked));
    s.set_hold(HoldReason::Locked, true);
    assert!(s.holding(HoldReason::Locked));
    assert!(!s.holding(HoldReason::ComputerControl));
    s.set_hold(HoldReason::Locked, false);
    assert!(!s.holding(HoldReason::Locked));
}
