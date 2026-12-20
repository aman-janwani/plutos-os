//! Every action the helper performs (Task 30), decided in one place that the
//! pure tests can reach: the shell is asked first (R5), then Pikko's own
//! surfaces are kept out of reach, then the points are found against the
//! layout as it is now. The live parts (the virtual devices, the accessibility
//! read) sit behind `Surface`.

use async_trait::async_trait;
use pikko_agent::computer::pap::CHANGED;
use pikko_agent::computer::rules::{
    RIGHTS_SECTION, RIGHTS_WORDS, SETTINGS_APP, SETTINGS_WORDS, in_rights_section,
};
use pikko_agent::computer::{
    Button, ComputerAction, Dir, Element, HelperError, NeverShow, Point, Rect, Target,
};

use super::elements::{self, GuardState, ShellGuard};
use crate::logic;

/// What a person hears when the action would have touched Pikko's own window.
pub const PIKKO_OWN: &str = "That belongs to Plutos, so I didn't touch it.";
const NOT_FOUND: &str = "I can't find that on screen.";
const CANT_OPEN: &str = "I can't open that.";

/// One input action, with every point already found.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Click(Point, Button, u8),
    Drag(Point, Point),
    Scroll(Option<Point>, Dir, u8),
    Type(String),
    Press(String),
    /// An app verb's own shortcut (`Ctrl+S`), as its fallback (Task 17).
    Shortcut(String),
}

/// The live side of the helper.
#[async_trait]
pub trait Surface: Send + Sync {
    /// What the person never wants shown or touched.
    fn never_show(&self) -> &NeverShow;
    /// Called once the shell has allowed the action and before it starts.
    async fn begin(&self) {}
    /// The screens as they are right now.
    async fn screens(&self) -> Result<Vec<Rect>, HelperError>;
    /// The elements, read after the guard answered.
    async fn elements(
        &self,
        state: &GuardState,
        screens: &[Rect],
    ) -> Result<Vec<Element>, HelperError>;
    /// Does the action with the points found.
    async fn run(&self, act: Act, screens: Vec<Rect>) -> Result<(), HelperError>;
    /// The element a PAP ref (`#45`, `[save]`) names in the desktop as it
    /// is now, read after the guard answered (F1; see `Desktop::ref_now`):
    /// a key in the tree of seq `pap_seq` (the one the model saw), or
    /// unique on the whole desktop when that tree isn't known. None for a
    /// ref it doesn't name, and from a helper that reads no app trees.
    async fn pap_ref(
        &self,
        state: &GuardState,
        screens: &[Rect],
        r: &str,
        pap_seq: Option<u64>,
    ) -> Result<Option<Element>, HelperError> {
        let _ = (state, screens, r, pap_seq);
        Ok(None)
    }
    /// The window that has the keyboard right now, as (its own app id, its
    /// title); None when none has, and from a helper that can't tell.
    async fn focused_window(&self) -> Result<Option<(String, String)>, HelperError> {
        Ok(None)
    }
    /// Why no click or keystroke may land at `at` (screen points; None for
    /// keys, which go to the focused window): a Settings window or a
    /// see-only part (`pap::invoke::input_refusal`). None when it may, and
    /// from a helper that reads no app trees.
    async fn input_refusal(
        &self,
        state: &GuardState,
        at: Option<Point>,
    ) -> Result<Option<&'static str>, HelperError> {
        let _ = (state, at);
        Ok(None)
    }
}

/// Refuses `act` if it would land in a Settings window or a see-only part.
/// Scrolling changes nothing, so it may.
async fn refuse_where_it_lands(
    surface: &dyn Surface,
    state: &GuardState,
    act: &Act,
) -> Result<(), HelperError> {
    let lands: Vec<Option<Point>> = match act {
        Act::Click(p, ..) => vec![Some(*p)],
        Act::Drag(from, to) => vec![Some(*from), Some(*to)],
        Act::Type(_) | Act::Press(_) | Act::Shortcut(_) => vec![None],
        Act::Scroll(..) => vec![],
    };
    for at in lands {
        if let Some(why) = surface.input_refusal(state, at).await? {
            return Err(HelperError::Failed(why.into()));
        }
    }
    Ok(())
}

/// Settings' "Apps Plutos can see and use" is never acted on, in any loop
/// (Task 25): no click or drag lands on one of its switches in a Settings
/// window, and no key goes to a Settings window while they are on screen
/// (fail closed: which control has the keyboard isn't known here).
async fn refuse_rights_section(
    surface: &dyn Surface,
    state: &GuardState,
    screens: &[Rect],
    act: &Act,
) -> Result<(), HelperError> {
    let lands: Vec<Option<Point>> = match act {
        Act::Click(p, ..) => vec![Some(*p)],
        Act::Drag(from, to) => vec![Some(*from), Some(*to)],
        Act::Type(_) | Act::Press(_) | Act::Shortcut(_) => vec![None],
        Act::Scroll(..) => vec![],
    };
    for at in lands {
        // Only where a Settings window takes it.
        if surface.input_refusal(state, at).await? != Some(SETTINGS_WORDS) {
            continue;
        }
        let list = surface.elements(state, screens).await?;
        if rights_hit(&list, at) {
            return Err(HelperError::Failed(RIGHTS_WORDS.into()));
        }
    }
    Ok(())
}

/// How far around the section's heading and switches its area reaches (the
/// gaps of a label, a card's padding).
const RIGHTS_MARGIN: f64 = 24.0;

/// Whether input at `at` (None: keys to the focused Settings window) may
/// reach Settings' rights section, by `list` (the elements read now):
/// - a point anywhere in the section's area: from its heading to its last
///   switch, with [`RIGHTS_MARGIN`] around, not only on a switch;
/// - keys while the section is on screen;
/// - and either, fail closed, while a Settings window there was read only
///   in part or not at all (a whole-window must-hide element): its switches
///   may be there unlisted.
fn rights_hit(list: &[Element], at: Option<Point>) -> bool {
    let settings = |e: &&Element| e.app_bundle == SETTINGS_APP;
    let unread = list
        .iter()
        .filter(settings)
        .filter(|e| e.role == "AXWindow" && e.secure)
        .any(|w| at.is_none_or(|p| w.frame.contains(p)));
    if unread {
        return true;
    }
    let parts: Vec<&Rect> = list
        .iter()
        .filter(settings)
        .filter(|e| in_rights_section(e) || e.name.trim() == RIGHTS_SECTION)
        .map(|e| &e.frame)
        .collect();
    let (Some(p), Some(first)) = (at, parts.first()) else {
        return at.is_none() && !parts.is_empty();
    };
    let mut area = (
        first.x,
        first.y,
        first.x + first.width,
        first.y + first.height,
    );
    for r in &parts[1..] {
        area.0 = area.0.min(r.x);
        area.1 = area.1.min(r.y);
        area.2 = area.2.max(r.x + r.width);
        area.3 = area.3.max(r.y + r.height);
    }
    p.x >= area.0 - RIGHTS_MARGIN
        && p.x < area.2 + RIGHTS_MARGIN
        && p.y >= area.1 - RIGHTS_MARGIN
        && p.y < area.3 + RIGHTS_MARGIN
}

/// Presses an app verb's own shortcut (Task 17's fallback for a read verb
/// whose app didn't answer): the shell is asked first, and it is refused in
/// a system prompt, in Plutos's own surfaces, in a Settings window and in a
/// see-only part, as typing is.
pub async fn perform_shortcut(
    guard: &dyn ShellGuard,
    surface: &dyn Surface,
    combo: &str,
) -> Result<(), HelperError> {
    let state = elements::check(guard).await?;
    if state.system_prompt || state.protected_focus {
        return Err(own());
    }
    let act = Act::Shortcut(combo.to_string());
    refuse_where_it_lands(surface, &state, &act).await?;
    surface.begin().await;
    let screens = surface.screens().await?;
    surface.run(act, screens).await
}

fn own() -> HelperError {
    HelperError::Failed(PIKKO_OWN.into())
}

fn in_protected(state: &GuardState, p: Point) -> bool {
    state.protected.iter().any(|r| r.rect.contains(p))
}

/// A drag is refused if it starts, ends or passes through Pikko's surfaces.
fn drag_touches_protected(state: &GuardState, from: Point, to: Point) -> bool {
    !state.protected.is_empty()
        && logic::drag_path(from, to, 64)
            .into_iter()
            .chain([from, to])
            .any(|p| in_protected(state, p))
}

fn find<'a>(
    list: &'a [Element],
    id: &pikko_agent::computer::ElementId,
) -> Result<&'a Element, HelperError> {
    list.iter()
        .find(|e| e.id == *id)
        .ok_or_else(|| HelperError::Failed(NOT_FOUND.into()))
}

/// The element `id` names. A PAP ref (`#45`, or a key unique in the tree)
/// is looked for in the desktop's PAP tree read now (F1); anything else, and
/// a ref the tree doesn't have, in today's element list. Today's ids
/// (`<pid>:<path>`, `shell:…`) never cost a tree read.
async fn target(
    surface: &dyn Surface,
    state: &GuardState,
    screens: &[Rect],
    id: &pikko_agent::computer::ElementId,
    pap_seq: Option<u64>,
) -> Result<Element, HelperError> {
    if !logic::is_element_id(&id.0)
        && let Some(e) = surface.pap_ref(state, screens, &id.0, pap_seq).await?
    {
        return Ok(e);
    }
    let list = surface.elements(state, screens).await?;
    find(&list, id).cloned()
}

/// Does `a`. Look, Done, GiveUp and AskUser are the daemon's own and need
/// nothing here. No shell, or one that doesn't answer, means nothing happens.
pub async fn perform(
    guard: &dyn ShellGuard,
    surface: &dyn Surface,
    a: &ComputerAction,
) -> Result<(), HelperError> {
    perform_seen(guard, surface, a, None).await
}

/// `perform`, with `pap_seq` the seq of the PAP tree the model saw: a key
/// ref in `a` is resolved in that tree (see `Surface::pap_ref`).
pub async fn perform_seen(
    guard: &dyn ShellGuard,
    surface: &dyn Surface,
    a: &ComputerAction,
    pap_seq: Option<u64>,
) -> Result<(), HelperError> {
    perform_checked(guard, surface, a, pap_seq, None).await
}

/// A named action's press in place of an invoke (Task 17): a click at the
/// centre of desktop node `id` as it is now, through every check `perform`
/// makes, and only while the node is still called `name`, the name it had
/// in tree `seq`, which was judged. Otherwise `CHANGED`, nothing pressed.
pub async fn perform_press(
    guard: &dyn ShellGuard,
    surface: &dyn Surface,
    id: u64,
    seq: u64,
    name: &str,
) -> Result<(), HelperError> {
    let press = ComputerAction::Click {
        target: Target::Element(pikko_agent::computer::ElementId(format!("#{id}"))),
        button: Button::Left,
        count: 1,
    };
    perform_checked(guard, surface, &press, Some(seq), Some(name)).await
}

async fn perform_checked(
    guard: &dyn ShellGuard,
    surface: &dyn Surface,
    a: &ComputerAction,
    pap_seq: Option<u64>,
    expect_name: Option<&str>,
) -> Result<(), HelperError> {
    if matches!(
        a,
        ComputerAction::Look { .. }
            | ComputerAction::Done { .. }
            | ComputerAction::GiveUp { .. }
            | ComputerAction::AskUser { .. }
    ) {
        return Ok(());
    }
    let state = elements::check(guard).await?;
    if state.system_prompt {
        return Err(own());
    }
    if let ComputerAction::OpenApp { name } = a {
        // The shell opens it by name; the helper never runs a command.
        if !logic::app_name_ok(name) {
            return Err(HelperError::Failed(CANT_OPEN.into()));
        }
        return guard.open_app(name.trim()).await;
    }
    if state.protected_focus
        && matches!(
            a,
            ComputerAction::Type { .. } | ComputerAction::Press { .. }
        )
    {
        return Err(own());
    }
    surface.begin().await;
    // The layout is read now, so a screen unplugged since the last look is gone.
    let screens = surface.screens().await?;
    let checked = |p: Point| -> Result<Point, HelperError> {
        if in_protected(&state, p) {
            return Err(own());
        }
        if !logic::on_a_screen(p, &screens) {
            return Err(HelperError::Failed(super::input::OFF_SCREEN.into()));
        }
        Ok(p)
    };
    let act = match a {
        ComputerAction::Click {
            target: Target::Element(id),
            button,
            count,
        } => {
            let e = target(surface, &state, &screens, id, pap_seq).await?;
            if let Some(refused) = logic::refuse_hidden_target(&e, surface.never_show()) {
                return Err(refused);
            }
            // The rights switches in Settings, in any loop (Task 25).
            if in_rights_section(&e) {
                return Err(HelperError::Failed(RIGHTS_WORDS.into()));
            }
            if expect_name.is_some_and(|want| e.name != want) {
                return Err(HelperError::Failed(CHANGED.into()));
            }
            Act::Click(checked(logic::centre(&e.frame))?, *button, *count)
        }
        ComputerAction::Click {
            target: Target::Point(p),
            button,
            count,
        } => Act::Click(checked(*p)?, *button, *count),
        ComputerAction::Drag { from, to } => {
            let (from, to) = (checked(*from)?, checked(*to)?);
            if drag_touches_protected(&state, from, to) {
                return Err(own());
            }
            Act::Drag(from, to)
        }
        ComputerAction::Scroll {
            dir,
            amount,
            element,
        } => {
            let at = match element {
                Some(id) => {
                    let e = target(surface, &state, &screens, id, pap_seq).await?;
                    // A node of the PAP tree is judged as a click on it is.
                    if !logic::is_element_id(&id.0)
                        && let Some(refused) = logic::refuse_hidden_target(&e, surface.never_show())
                    {
                        return Err(refused);
                    }
                    Some(checked(logic::centre(&e.frame))?)
                }
                None => None,
            };
            Act::Scroll(at, *dir, *amount)
        }
        ComputerAction::Type { text } => {
            logic::type_chunks(text)?; // the cap, and no control characters
            Act::Type(text.clone())
        }
        ComputerAction::Press { combo } => Act::Press(combo.clone()),
        _ => {
            return Err(HelperError::Failed(
                "That isn't something I do on screen.".into(),
            ));
        }
    };
    // In the text loop (a perform with the seq of the tree the model saw)
    // no click or keystroke lands in a Settings window or a see-only part
    // (Task 17). Today's screenshot loop sends no seq and acts there as it
    // always has: Settings is look-only in text mode only.
    if pap_seq.is_some() {
        refuse_where_it_lands(surface, &state, &act).await?;
    }
    // Whatever the loop, nothing lands on what Plutos may see and use.
    refuse_rights_section(surface, &state, &screens, &act).await?;
    // Keys go to whatever has the keyboard when they are sent, which may not
    // be what had it when the action was judged.
    if matches!(act, Act::Type(_) | Act::Press(_) | Act::Shortcut(_))
        && let Some((app_id, title)) = surface.focused_window().await?
        && let Some(refused) = logic::refuse_keys_to(&app_id, &title, surface.never_show())
    {
        return Err(refused);
    }
    surface.run(act, screens).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pikko::elements::{FakeGuard, ProtectedRect};
    use pikko_agent::computer::ElementId;
    use std::sync::Mutex;

    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect {
            x,
            y,
            width: w,
            height: h,
        }
    }
    fn pt(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    struct FakeSurface {
        screens: Mutex<Vec<Rect>>,
        elements: Vec<Element>,
        ran: Mutex<Vec<Act>>,
        never: NeverShow,
        pap: Option<pap_tree::Mirror>,
        /// A tree the helper keeps, by seq.
        pap_seen: Option<(u64, pap_tree::Mirror)>,
        pap_reads: Mutex<usize>,
        /// Where input is refused, and with what words; None for keys.
        refuse: Vec<(Option<Rect>, &'static str)>,
        /// The window that has the keyboard as keys are sent.
        focused: Mutex<Option<(String, String)>>,
    }
    impl FakeSurface {
        fn new(elements: Vec<Element>) -> Self {
            Self {
                screens: Mutex::new(vec![r(0.0, 0.0, 1440.0, 900.0)]),
                elements,
                ran: Mutex::new(vec![]),
                never: NeverShow::default(),
                pap: None,
                pap_seen: None,
                pap_reads: Mutex::new(0),
                refuse: vec![],
                focused: Mutex::new(None),
            }
        }
        fn ran(&self) -> Vec<Act> {
            self.ran.lock().unwrap().clone()
        }
    }
    #[async_trait]
    impl Surface for FakeSurface {
        fn never_show(&self) -> &NeverShow {
            &self.never
        }
        async fn screens(&self) -> Result<Vec<Rect>, HelperError> {
            Ok(self.screens.lock().unwrap().clone())
        }
        async fn elements(&self, _: &GuardState, _: &[Rect]) -> Result<Vec<Element>, HelperError> {
            Ok(self.elements.clone())
        }
        async fn run(&self, act: Act, _: Vec<Rect>) -> Result<(), HelperError> {
            self.ran.lock().unwrap().push(act);
            Ok(())
        }
        async fn pap_ref(
            &self,
            _: &GuardState,
            _: &[Rect],
            r: &str,
            pap_seq: Option<u64>,
        ) -> Result<Option<Element>, HelperError> {
            *self.pap_reads.lock().unwrap() += 1;
            let seen = self
                .pap_seen
                .as_ref()
                .filter(|(seq, _)| Some(*seq) == pap_seq)
                .map(|(_, m)| m);
            Ok(self
                .pap
                .as_ref()
                .and_then(|now| crate::pap::desktop::ref_element_seen(now, seen, r)))
        }
        async fn focused_window(&self) -> Result<Option<(String, String)>, HelperError> {
            Ok(self.focused.lock().unwrap().clone())
        }
        async fn input_refusal(
            &self,
            _: &GuardState,
            at: Option<Point>,
        ) -> Result<Option<&'static str>, HelperError> {
            Ok(self
                .refuse
                .iter()
                .find(|(area, _)| match (area, at) {
                    (Some(a), Some(p)) => a.contains(p),
                    (None, None) => true,
                    _ => false,
                })
                .map(|(_, w)| *w))
        }
    }

    #[tokio::test]
    async fn no_click_or_key_lands_in_settings_or_a_see_only_part() {
        use crate::pap::invoke::{SEE_ONLY_WORDS, SETTINGS_WORDS};
        // A perform with a tree seq is the text loop's.
        const SEQ: Option<u64> = Some(7);
        let settings = r(700.0, 50.0, 500.0, 400.0);
        let mut s = FakeSurface::new(vec![el("wifi", false, r(720.0, 60.0, 40.0, 20.0))]);
        s.refuse = vec![
            (Some(settings), SETTINGS_WORDS),
            (Some(r(100.0, 100.0, 50.0, 50.0)), SEE_ONLY_WORDS),
        ];
        let g = FakeGuard::new(GuardState::default());
        // A point, an element's centre, either end of a drag.
        for a in [
            click(pt(900.0, 200.0)),
            ComputerAction::Click {
                target: Target::Element(ElementId("wifi".into())),
                button: Button::Left,
                count: 1,
            },
            ComputerAction::Drag {
                from: pt(10.0, 10.0),
                to: pt(900.0, 200.0),
            },
        ] {
            assert_eq!(
                words(perform_seen(&g, &s, &a, SEQ).await.unwrap_err()),
                SETTINGS_WORDS
            );
        }
        assert_eq!(
            words(
                perform_seen(&g, &s, &click(pt(120.0, 120.0)), SEQ)
                    .await
                    .unwrap_err()
            ),
            SEE_ONLY_WORDS
        );
        // Scrolling there changes nothing: it goes through.
        let scroll = ComputerAction::Scroll {
            dir: Dir::Down,
            amount: 1,
            element: Some(ElementId("wifi".into())),
        };
        perform_seen(&g, &s, &scroll, SEQ).await.unwrap();
        assert_eq!(s.ran().len(), 1);
        // Keys go to the focused window: refused when it is Settings.
        s.refuse.push((None, SETTINGS_WORDS));
        for a in [
            ComputerAction::Type { text: "x".into() },
            ComputerAction::Press {
                combo: "enter".into(),
            },
        ] {
            assert_eq!(
                words(perform_seen(&g, &s, &a, SEQ).await.unwrap_err()),
                SETTINGS_WORDS
            );
        }
        assert_eq!(
            words(perform_shortcut(&g, &s, "Ctrl+S").await.unwrap_err()),
            SETTINGS_WORDS
        );
        assert_eq!(s.ran().len(), 1, "only the scroll ran");
        // Elsewhere a shortcut runs; never in a system prompt or Plutos's own.
        s.refuse.clear();
        perform_shortcut(&g, &s, "Ctrl+S").await.unwrap();
        assert_eq!(s.ran().last(), Some(&Act::Shortcut("Ctrl+S".into())));
        let g = FakeGuard::new(GuardState {
            protected_focus: true,
            ..GuardState::default()
        });
        assert_eq!(
            words(perform_shortcut(&g, &s, "Ctrl+S").await.unwrap_err()),
            PIKKO_OWN
        );
    }

    /// Today's screenshot loop (no tree seq) clicks and types in Settings,
    /// and in a part an app marks see-only, as it does without PAP: Settings
    /// is look-only in text mode only.
    #[tokio::test]
    async fn screenshot_loop_clicks_and_types_in_settings_as_before() {
        use crate::pap::invoke::{SEE_ONLY_WORDS, SETTINGS_WORDS};
        let settings = r(700.0, 50.0, 500.0, 400.0);
        let mut s = FakeSurface::new(vec![el("wifi", false, r(720.0, 60.0, 40.0, 20.0))]);
        s.refuse = vec![
            (Some(settings), SETTINGS_WORDS),
            (Some(r(100.0, 100.0, 50.0, 50.0)), SEE_ONLY_WORDS),
            (None, SETTINGS_WORDS),
        ];
        let g = FakeGuard::new(GuardState::default());
        let acts = [
            click(pt(900.0, 200.0)),
            ComputerAction::Click {
                target: Target::Element(ElementId("wifi".into())),
                button: Button::Left,
                count: 1,
            },
            ComputerAction::Drag {
                from: pt(10.0, 10.0),
                to: pt(900.0, 200.0),
            },
            click(pt(120.0, 120.0)),
            ComputerAction::Type { text: "x".into() },
            ComputerAction::Press {
                combo: "enter".into(),
            },
        ];
        for a in &acts {
            perform(&g, &s, a).await.unwrap();
        }
        assert_eq!(s.ran().len(), acts.len(), "every one ran");
    }

    /// Settings' rights switches (Task 25) are never acted on, in any loop:
    /// a click on one by id or at its spot, a drag onto it, or keys while
    /// Settings shows them; the rest of Settings is as before.
    #[tokio::test]
    async fn the_rights_switches_are_never_acted_on_in_any_loop() {
        use crate::pap::invoke::SETTINGS_WORDS;
        let settings = r(700.0, 50.0, 500.0, 400.0);
        let mut use_switch = el("use", false, r(720.0, 300.0, 60.0, 20.0));
        use_switch.name = "Use".into();
        use_switch.role = "switch".into();
        use_switch.app_bundle = pikko_agent::computer::rules::SETTINGS_APP.into();
        let mut wifi = el("wifi", false, r(720.0, 60.0, 40.0, 20.0));
        wifi.app_bundle = pikko_agent::computer::rules::SETTINGS_APP.into();
        let mut s = FakeSurface::new(vec![use_switch, wifi]);
        s.refuse = vec![(Some(settings), SETTINGS_WORDS)];
        let g = FakeGuard::new(GuardState::default());
        let by_id = |id: &str| ComputerAction::Click {
            target: Target::Element(ElementId(id.into())),
            button: Button::Left,
            count: 1,
        };
        for seq in [None, Some(7)] {
            for a in [
                by_id("use"),
                click(pt(730.0, 305.0)),
                ComputerAction::Drag {
                    from: pt(10.0, 10.0),
                    to: pt(730.0, 305.0),
                },
            ] {
                let why = words(perform_seen(&g, &s, &a, seq).await.unwrap_err());
                // The text loop refuses all of Settings first; either way, no.
                assert!(
                    why == RIGHTS_WORDS || why == SETTINGS_WORDS,
                    "{seq:?} {a:?}: {why}"
                );
            }
        }
        // Today's loop: the rest of Settings as before.
        perform(&g, &s, &by_id("wifi")).await.unwrap();
        perform(&g, &s, &click(pt(900.0, 200.0))).await.unwrap();
        assert_eq!(s.ran().len(), 2);
        // Keys while Settings has the keyboard and shows the switches.
        s.refuse.push((None, SETTINGS_WORDS));
        let typed = perform(&g, &s, &ComputerAction::Type { text: " ".into() }).await;
        assert_eq!(words(typed.unwrap_err()), RIGHTS_WORDS);
        assert_eq!(s.ran().len(), 2, "nothing more ran");
    }

    /// ADR-0037: keys are judged against the window that has the keyboard
    /// when they are sent. Plutos Browser's fill window (or a private
    /// window) that took the keyboard after the action was judged gets none.
    #[tokio::test]
    async fn keys_never_reach_a_never_shown_window_that_took_the_keyboard() {
        let s = FakeSurface::new(vec![]);
        let g = FakeGuard::new(GuardState::default());
        let enter = ComputerAction::Press {
            combo: "enter".into(),
        };
        let typed = ComputerAction::Type { text: "ada".into() };
        for (app_id, title) in [
            ("org.pikkoos.Browser.Fill", ""),
            ("ORG.PIKKOOS.BROWSER.PRIVATE", "Private window"),
            ("org.example.Other", "New Incognito tab"),
        ] {
            *s.focused.lock().unwrap() = Some((app_id.into(), title.into()));
            for a in [&enter, &typed] {
                assert_eq!(
                    words(perform(&g, &s, a).await.unwrap_err()),
                    "I'm not allowed to use that app or window.",
                    "{app_id}"
                );
            }
        }
        assert!(s.ran().is_empty(), "no key was sent");
        // The browser's ordinary window takes them.
        *s.focused.lock().unwrap() = Some((
            "org.pikkoos.Browser".into(),
            "Example – Plutos Browser".into(),
        ));
        perform(&g, &s, &enter).await.unwrap();
        assert_eq!(s.ran(), vec![Act::Press("enter".into())]);
    }

    /// Fix round 2: anywhere in the section's area (between a label and its
    /// switch, a card's padding, the heading), and a Settings window read
    /// only in part, count as the section; the rest of Settings doesn't.
    #[test]
    fn the_rights_area_and_a_part_read_settings_window_are_refused() {
        let settings = |mut e: Element, name: &str| {
            e.name = name.into();
            e.app_bundle = SETTINGS_APP.into();
            e
        };
        let heading = settings(el("h", false, r(720.0, 200.0, 300.0, 24.0)), RIGHTS_SECTION);
        let see = settings(el("s", false, r(740.0, 260.0, 60.0, 20.0)), "See");
        let teach = settings(el("t", false, r(900.0, 400.0, 60.0, 20.0)), "Teach");
        let wifi = settings(el("w", false, r(720.0, 60.0, 40.0, 20.0)), "Wi-Fi");
        let list = vec![heading, see, teach, wifi.clone()];
        // Between the switches, in a gap beside one, at the heading.
        for p in [
            pt(850.0, 330.0),
            pt(805.0, 265.0),
            pt(730.0, 205.0),
            pt(975.0, 435.0),
        ] {
            assert!(rights_hit(&list, Some(p)), "{p:?}");
        }
        // The rest of Settings, and far from the section.
        assert!(!rights_hit(&list, Some(pt(730.0, 65.0))));
        assert!(!rights_hit(&list, Some(pt(1100.0, 600.0))));
        assert!(rights_hit(&list, None), "keys while it is on screen");
        assert!(
            !rights_hit(std::slice::from_ref(&wifi), None),
            "keys elsewhere in Settings"
        );
        // A Settings window read only in part: its switches may be unlisted.
        let mut part = settings(
            el("win", true, r(700.0, 50.0, 500.0, 600.0)),
            "window that didn't answer",
        );
        part.role = "AXWindow".into();
        let list = vec![wifi, part];
        assert!(rights_hit(&list, Some(pt(730.0, 65.0))));
        assert!(rights_hit(&list, None));
        assert!(!rights_hit(&list, Some(pt(100.0, 100.0))), "outside it");
    }

    fn el(id: &str, secure: bool, frame: Rect) -> Element {
        Element {
            id: ElementId(id.into()),
            role: "AXButton".into(),
            name: id.into(),
            frame,
            secure,
            enabled: true,
            app_bundle: "org.pikkoos.CcPractice".into(),
            window_title: "Practice".into(),
            default_button: false,
            default_button_unknown: false,
        }
    }
    fn card() -> GuardState {
        GuardState {
            protected: vec![ProtectedRect {
                rect: r(500.0, 400.0, 300.0, 200.0),
                what: "approval card".into(),
            }],
            ..GuardState::default()
        }
    }
    fn click(p: Point) -> ComputerAction {
        ComputerAction::Click {
            target: Target::Point(p),
            button: Button::Left,
            count: 1,
        }
    }
    fn words(e: HelperError) -> String {
        match e {
            HelperError::Failed(w) => w,
            other => format!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn click_inside_protected_rect_refused() {
        let (g, s) = (FakeGuard::new(card()), FakeSurface::new(vec![]));
        let err = perform(&g, &s, &click(pt(600.0, 500.0))).await.unwrap_err();
        assert_eq!(words(err), PIKKO_OWN);
        assert!(s.ran().is_empty());
        // Outside the card it goes through.
        perform(&g, &s, &click(pt(100.0, 100.0))).await.unwrap();
        assert_eq!(s.ran(), vec![Act::Click(pt(100.0, 100.0), Button::Left, 1)]);
        // A drag that starts, ends or crosses the card is refused too.
        for (a, b) in [
            (pt(600.0, 500.0), pt(10.0, 10.0)),
            (pt(10.0, 10.0), pt(600.0, 500.0)),
            (pt(100.0, 500.0), pt(1000.0, 500.0)),
        ] {
            let err = perform(&g, &s, &ComputerAction::Drag { from: a, to: b })
                .await
                .unwrap_err();
            assert_eq!(words(err), PIKKO_OWN);
        }
    }

    #[tokio::test]
    async fn type_while_protected_focus_refused() {
        let g = FakeGuard::new(GuardState {
            protected_focus: true,
            ..GuardState::default()
        });
        let s = FakeSurface::new(vec![]);
        let err = perform(
            &g,
            &s,
            &ComputerAction::Type {
                text: "hello".into(),
            },
        )
        .await
        .unwrap_err();
        assert_eq!(words(err), PIKKO_OWN);
        let err = perform(
            &g,
            &s,
            &ComputerAction::Press {
                combo: "enter".into(),
            },
        )
        .await
        .unwrap_err();
        assert_eq!(words(err), PIKKO_OWN);
        assert!(s.ran().is_empty());
        // A click elsewhere is not a keystroke into the surface.
        perform(&g, &s, &click(pt(5.0, 5.0))).await.unwrap();
    }

    #[tokio::test]
    async fn press_enter_while_system_prompt_refused() {
        let g = FakeGuard::new(GuardState {
            system_prompt: true,
            ..GuardState::default()
        });
        let s = FakeSurface::new(vec![]);
        for a in [
            ComputerAction::Press {
                combo: "enter".into(),
            },
            ComputerAction::Type { text: "x".into() },
            click(pt(5.0, 5.0)),
            ComputerAction::OpenApp {
                name: "Practice".into(),
            },
        ] {
            assert_eq!(words(perform(&g, &s, &a).await.unwrap_err()), PIKKO_OWN);
        }
        assert!(s.ran().is_empty() && g.opened().is_empty());
    }

    #[tokio::test]
    async fn locked_and_shared_use_the_check_words() {
        let s = FakeSurface::new(vec![]);
        let g = FakeGuard::new(GuardState {
            locked: true,
            ..GuardState::default()
        });
        assert_eq!(
            words(perform(&g, &s, &click(pt(5.0, 5.0))).await.unwrap_err()),
            "Your screen is locked, so I stopped."
        );
        let g = FakeGuard::new(GuardState {
            shared: true,
            ..GuardState::default()
        });
        let a = ComputerAction::OpenApp {
            name: "Practice".into(),
        };
        assert_eq!(
            words(perform(&g, &s, &a).await.unwrap_err()),
            "Your screen is being shared with someone else, so I stopped."
        );
        assert!(s.ran().is_empty() && g.opened().is_empty());
        assert!(
            perform(&FakeGuard::silent(), &s, &click(pt(5.0, 5.0)))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn click_by_id_on_hidden_element_refused() {
        let s = FakeSurface::new(vec![
            el("pw", true, r(10.0, 10.0, 100.0, 30.0)),
            el("ok", false, r(200.0, 200.0, 100.0, 40.0)),
        ]);
        let g = FakeGuard::new(GuardState::default());
        let by_id = |id: &str| ComputerAction::Click {
            target: Target::Element(ElementId(id.into())),
            button: Button::Left,
            count: 1,
        };
        assert!(perform(&g, &s, &by_id("pw")).await.is_err());
        assert!(s.ran().is_empty());
        perform(&g, &s, &by_id("ok")).await.unwrap();
        assert_eq!(s.ran(), vec![Act::Click(pt(250.0, 220.0), Button::Left, 1)]);
        assert_eq!(
            words(perform(&g, &s, &by_id("gone")).await.unwrap_err()),
            "I can't find that on screen."
        );
    }

    #[tokio::test]
    async fn point_outside_layout_after_unplug_refused() {
        let s = FakeSurface::new(vec![]);
        s.screens
            .lock()
            .unwrap()
            .push(r(1440.0, 0.0, 1000.0, 800.0));
        let g = FakeGuard::new(GuardState::default());
        perform(&g, &s, &click(pt(2000.0, 300.0))).await.unwrap();
        // The second screen is unplugged: the layout is read again, so the same point is off screen.
        s.screens.lock().unwrap().pop();
        let err = perform(&g, &s, &click(pt(2000.0, 300.0)))
            .await
            .unwrap_err();
        assert_eq!(words(err), "That spot isn't on any screen.");
        assert_eq!(s.ran().len(), 1);
    }

    #[tokio::test]
    async fn open_app_goes_through_the_shell_and_never_a_command() {
        let (g, s) = (
            FakeGuard::new(GuardState::default()),
            FakeSurface::new(vec![]),
        );
        perform(
            &g,
            &s,
            &ComputerAction::OpenApp {
                name: "Practice".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(g.opened(), vec!["Practice".to_string()]);
        for bad in ["", "  ", "/usr/bin/xterm", "-a evil", "a\nb", "../x"] {
            let err = perform(&g, &s, &ComputerAction::OpenApp { name: bad.into() })
                .await
                .unwrap_err();
            assert_eq!(words(err), "I can't open that.", "{bad:?}");
        }
        assert_eq!(g.opened().len(), 1);
        assert!(s.ran().is_empty());
        // The no-op actions touch neither the shell nor the screen.
        perform(
            &FakeGuard::silent(),
            &s,
            &ComputerAction::Done {
                summary: "x".into(),
            },
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn type_cap_is_kept() {
        let (g, s) = (
            FakeGuard::new(GuardState::default()),
            FakeSurface::new(vec![]),
        );
        assert!(
            perform(
                &g,
                &s,
                &ComputerAction::Type {
                    text: "a".repeat(2001)
                }
            )
            .await
            .is_err()
        );
        perform(
            &g,
            &s,
            &ComputerAction::Type {
                text: "a".repeat(2000),
            },
        )
        .await
        .unwrap();
    }

    /// A desktop tree as the helper builds it: the card's pane (4) in
    /// front, the practice window (2) with a Save button (45, key "save")
    /// and a password field (46), a hidden window (3), and a KeePassXC
    /// window (5) that is, for a moment, not hidden.
    fn desktop() -> pap_tree::Mirror {
        pap_tree::Mirror::from_tree(7, 1, desktop_nodes(), Some(45))
    }

    fn desktop_nodes() -> Vec<pap_tree::Node> {
        use pap_tree::{Node, RectI, Role, States};
        let rect = |x, y, w, h| Some(RectI { x, y, w, h });
        let node = |id, role, key: Option<&str>, name: &str| Node {
            key: key.map(str::to_string),
            name: name.into(),
            states: States::ENABLED,
            ..Node::new(id, role)
        };
        vec![
            Node {
                children: vec![4, 2, 3, 5],
                bounds: rect(0, 0, 1440, 900),
                ..node(1, Role::Desktop, Some("desktop"), "")
            },
            Node {
                bounds: rect(500, 400, 300, 200),
                ..node(4, Role::Pane, None, "Plutos")
            },
            Node {
                bounds: rect(100, 50, 480, 360),
                children: vec![45, 46, 47],
                ..node(
                    2,
                    Role::Window,
                    Some("window.org.pikkoos.CcPractice"),
                    "Practice",
                )
            },
            Node {
                bounds: rect(110, 60, 100, 40),
                actions: vec![1],
                ..node(45, Role::Button, Some("save"), "Save")
            },
            Node {
                bounds: rect(110, 120, 200, 30),
                states: States::ENABLED | States::SECURE,
                ..node(46, Role::PasswordInput, Some("pw"), "Password")
            },
            // Its centre (1210,80) is outside the window: over another app.
            Node {
                bounds: rect(1200, 70, 20, 20),
                ..node(47, Role::Button, Some("away"), "Away")
            },
            Node {
                bounds: rect(700, 100, 400, 300),
                states: States::HIDDEN,
                ..node(3, Role::Window, None, "")
            },
            Node {
                bounds: rect(0, 700, 400, 150),
                children: vec![51],
                ..node(
                    5,
                    Role::Window,
                    Some("window.org.keepassxc.KeePassXC"),
                    "Vault",
                )
            },
            Node {
                bounds: rect(10, 710, 50, 20),
                ..node(51, Role::Button, Some("unlock"), "Unlock")
            },
        ]
    }

    #[tokio::test]
    async fn perform_resolves_pap_ref_to_node_centre() {
        let mut s = FakeSurface::new(vec![el("46:0.1", false, r(10.0, 10.0, 20.0, 20.0))]);
        s.pap = Some(desktop());
        let g = FakeGuard::new(card());
        let by_id = |id: &str| ComputerAction::Click {
            target: Target::Element(ElementId(id.into())),
            button: Button::Left,
            count: 1,
        };
        // Node 45 is at 110,60 (100 by 40): its centre is 160,80.
        let centre = Act::Click(pt(160.0, 80.0), Button::Left, 1);
        for r in ["#45", "save", "[save]", "[#45]"] {
            perform(&g, &s, &by_id(r)).await.unwrap();
            assert_eq!(s.ran().last(), Some(&centre), "{r}");
        }
        // A scroll at a node goes to its centre too.
        perform(
            &g,
            &s,
            &ComputerAction::Scroll {
                dir: Dir::Down,
                amount: 1,
                element: Some(ElementId("save".into())),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            s.ran().last(),
            Some(&Act::Scroll(Some(pt(160.0, 80.0)), Dir::Down, 1))
        );
        let done = s.ran().len();

        // A hidden window, a password field, the card's pane and a
        // never-show app's window are refused as today.
        for r in ["#3", "#46", "pw", "#4", "unlock", "#5", "#1", "desktop"] {
            assert_eq!(
                words(perform(&g, &s, &by_id(r)).await.unwrap_err()),
                "I'm not allowed to use that app or window.",
                "{r}"
            );
        }
        assert_eq!(s.ran().len(), done, "nothing was clicked");

        // A ref the tree doesn't have is looked for in today's list; a node
        // whose centre is outside its window isn't on screen.
        for r in ["#999", "#47", "away"] {
            assert_eq!(
                words(perform(&g, &s, &by_id(r)).await.unwrap_err()),
                "I can't find that on screen.",
                "{r}"
            );
        }
        assert_eq!(s.ran().len(), done, "nothing was clicked");
        // Today's element ids never cost a tree read.
        let reads = *s.pap_reads.lock().unwrap();
        perform(&g, &s, &by_id("46:0.1")).await.unwrap();
        assert_eq!(
            s.ran().last(),
            Some(&Act::Click(pt(20.0, 20.0), Button::Left, 1))
        );
        assert_eq!(*s.pap_reads.lock().unwrap(), reads);
    }

    /// A named action's press lands only on the node as it was judged: a
    /// node renamed since is not pressed.
    #[tokio::test]
    async fn a_press_in_place_of_an_invoke_needs_the_judged_name() {
        let mut s = FakeSurface::new(vec![]);
        s.pap = Some(pap_tree::Mirror::from_tree(9, 1, desktop_nodes(), Some(45)));
        let g = FakeGuard::new(card());
        let name = s.pap.as_ref().unwrap().node(45).unwrap().name.clone();
        assert_eq!(
            words(perform_press(&g, &s, 45, 9, "Send").await.unwrap_err()),
            CHANGED
        );
        assert!(s.ran().is_empty(), "not pressed");
        perform_press(&g, &s, 45, 9, &name).await.unwrap();
        assert_eq!(s.ran().len(), 1);
    }

    /// A key is resolved in the tree the model saw (the request's
    /// `pap_seq`; here a Focused read of the practice window), an id
    /// desktop-wide. With no seq, or one the helper doesn't keep, a key must
    /// be unique on the whole desktop.
    #[tokio::test]
    async fn perform_resolves_a_key_where_the_model_looked() {
        use pap_tree::{Node, RectI, Role, States};
        let rect = |x, y, w, h| Some(RectI { x, y, w, h });
        // Now: another window (6) has a "save" (61) too.
        let mut now = desktop_nodes();
        now[0].children.push(6);
        now.push(Node {
            key: Some("window.org.example.Other".into()),
            name: "Other".into(),
            bounds: rect(900, 450, 400, 300),
            children: vec![61, 62],
            ..Node::new(6, Role::Window)
        });
        now.push(Node {
            key: Some("close".into()),
            name: "Close".into(),
            states: States::ENABLED,
            bounds: rect(1010, 460, 100, 40),
            ..Node::new(62, Role::Button)
        });
        now.push(Node {
            key: Some("save".into()),
            name: "Save".into(),
            states: States::ENABLED,
            bounds: rect(910, 460, 100, 40),
            ..Node::new(61, Role::Button)
        });
        // What the model saw: a Focused read of the practice window.
        let mut seen: Vec<Node> = desktop_nodes()
            .into_iter()
            .filter(|n| [1, 2, 45].contains(&n.id))
            .collect();
        seen[0].children = vec![2];
        seen[1].children = vec![45];

        let mut s = FakeSurface::new(vec![]);
        s.pap = Some(pap_tree::Mirror::from_tree(9, 1, now, Some(45)));
        let g = FakeGuard::new(card());
        let click = |id: &str| ComputerAction::Click {
            target: Target::Element(ElementId(id.into())),
            button: Button::Left,
            count: 1,
        };
        s.pap_seen = Some((8, pap_tree::Mirror::from_tree(8, 1, seen, Some(45))));
        // No seq, or one not kept: "save" is in two windows, so names
        // nothing; "close" only in one, so names it.
        for seq in [None, Some(7)] {
            assert_eq!(
                words(
                    perform_seen(&g, &s, &click("[save]"), seq)
                        .await
                        .unwrap_err()
                ),
                "I can't find that on screen.",
                "{seq:?}"
            );
            perform_seen(&g, &s, &click("[close]"), seq).await.unwrap();
            assert_eq!(
                s.ran().last(),
                Some(&Act::Click(pt(1060.0, 480.0), Button::Left, 1)),
                "{seq:?}"
            );
        }
        for r in ["save", "[save]"] {
            perform_seen(&g, &s, &click(r), Some(8)).await.unwrap();
            assert_eq!(
                s.ran().last(),
                Some(&Act::Click(pt(160.0, 80.0), Button::Left, 1)),
                "{r}: the Save the model saw"
            );
        }
        // An id names a node anywhere on the desktop.
        perform(&g, &s, &click("#61")).await.unwrap();
        assert_eq!(
            s.ran().last(),
            Some(&Act::Click(pt(960.0, 480.0), Button::Left, 1))
        );
        // And is still refused where today's checks refuse.
        let done = s.ran().len();
        for r in ["#3", "#46", "#4", "#5"] {
            assert_eq!(
                words(perform(&g, &s, &click(r)).await.unwrap_err()),
                "I'm not allowed to use that app or window.",
                "{r}"
            );
        }
        assert_eq!(s.ran().len(), done);
    }
}
