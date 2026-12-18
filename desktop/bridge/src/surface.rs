//! Which surface may call which namespace (design 7.4).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// A web surface the shell hosts. The host knows which surface a message
/// came from; the message itself never says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../ui/src/gen/")]
pub enum Surface {
    MenuBar,
    Dock,
    ControlCentre,
    NotificationHistory,
    Banners,
    Osd,
    CommandBar,
    Dialog,
    WallpaperPicker,
    /// The full-screen overview of spaces and the go-back-in-time strip
    /// (Super+Tab).
    Overview,
    /// Every app, in sections (the dock's All apps, the command bar's Apps).
    AppsGrid,
    /// The screenshot and screen-recording bar (Shift+Print, the command
    /// bar's "Screenshot bar").
    ScreenshotBar,
    /// The "Pikko is using your computer" bar (computer control), one per
    /// screen. Its folder and test-hook name are `ccbar`.
    #[serde(rename = "ccbar")]
    ComputerControlBar,
    /// The lock screen, one per output (SP3).
    Lock,
    /// The login greeter (SP3).
    Greeter,
    /// First-run, a full-screen surface of the shell (SP3).
    FirstRun,
    /// The conversation home: the thread, the jobs rail and the composer,
    /// below every window on the main display.
    Home,
    /// The teach layer (PAP Task 31): the marks Plutos draws over the
    /// screen to show a person where to click, one per screen, over
    /// everything. It never takes a click or the keyboard, publishes no
    /// tree and is never in a picture the assistant sees.
    Teach,
    TestPage,
}

/// The group a call belongs to; permissions are granted per namespace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../ui/src/gen/")]
pub enum Namespace {
    Surface,
    Shell,
    Agent,
    Apps,
    Windows,
    Net,
    Bt,
    Sound,
    Display,
    Focus,
    Notify,
    Search,
    Clip,
    Snippets,
    Power,
    Displays,
    Wallpaper,
    Lock,
    Greeter,
    FirstRun,
    /// Pause, resume or stop a computer-control session (the bar's buttons).
    Cc,
    /// Presenting on another screen (the menu bar's item).
    Present,
    /// Spaces and the timeline (the overview).
    Spaces,
    /// Screenshots and screen recording (the screenshot bar).
    Capture,
    /// Apps running in the background shown in the menu bar: the player's
    /// buttons and tray icons' clicks and menus.
    Background,
    /// Crash notices: "Send a report" (banners and the history panel).
    Crash,
    /// The conversation home: its thread, its jobs, its files.
    Home,
    /// PAP: the page's tree for the agent, see-only (`pap_open`,
    /// `pap_frame`). Only the surfaces [`pap_surface_name`] lists.
    Pap,
}

/// The name a surface's PAP tree goes by (`shell.<name>` under the helper's
/// desktop root, F15), for the four surfaces that publish one: the dock,
/// the menu bar, the app grid and the home (Question 4's default). They
/// publish see-only trees: no actions, no verbs, and the host refuses every
/// invoke. Every other surface is `None` and never starts a provider: the
/// cc bar, banners, dialogs, cards, the lock screen, the greeter, first-run
/// and every surface added later until it is listed here.
pub fn pap_surface_name(s: Surface) -> Option<&'static str> {
    match s {
        Surface::Dock => Some("dock"),
        Surface::MenuBar => Some("menubar"),
        Surface::AppsGrid => Some("appgrid"),
        Surface::Home => Some("home"),
        _ => None,
    }
}

/// Whether surface `s` may make calls in namespace `ns`. Anything not
/// listed is refused, so a new namespace starts out allowed nowhere.
pub fn allowed(s: Surface, ns: Namespace) -> bool {
    use Namespace as N;
    // One list says who publishes a tree.
    if ns == N::Pap {
        return pap_surface_name(s).is_some();
    }
    match s {
        Surface::MenuBar => matches!(
            ns,
            N::Surface | N::Shell | N::Power | N::Present | N::Background
        ),
        // The dock also ends the first-run tour (the host takes only
        // `FirstRunTourDone` from it).
        Surface::Dock => matches!(
            ns,
            N::Surface | N::Shell | N::Agent | N::Apps | N::Windows | N::FirstRun
        ),
        Surface::ControlCentre => matches!(
            ns,
            N::Surface | N::Shell | N::Agent | N::Net | N::Bt | N::Sound | N::Display | N::Focus
        ),
        Surface::NotificationHistory | Surface::Banners => {
            matches!(ns, N::Surface | N::Notify | N::Crash)
        }
        Surface::Osd => matches!(ns, N::Surface),
        Surface::CommandBar => matches!(
            ns,
            N::Surface
                | N::Shell
                | N::Agent
                | N::Apps
                | N::Windows
                | N::Search
                | N::Clip
                | N::Snippets
                | N::Power
        ),
        Surface::Dialog => matches!(ns, N::Surface | N::Power | N::Displays),
        Surface::WallpaperPicker => matches!(ns, N::Surface | N::Wallpaper),
        Surface::Overview => matches!(ns, N::Surface | N::Spaces | N::Windows | N::Agent),
        Surface::AppsGrid => matches!(ns, N::Surface | N::Apps | N::Agent),
        Surface::ScreenshotBar => matches!(ns, N::Surface | N::Capture),
        Surface::ComputerControlBar => matches!(ns, N::Surface | N::Cc),
        // The sign-in surfaces reach only their own namespace: the host, not
        // the page, talks to PAM, greetd and agentd.
        Surface::Lock => matches!(ns, N::Surface | N::Lock),
        Surface::Greeter => matches!(ns, N::Surface | N::Greeter),
        Surface::FirstRun => matches!(ns, N::Surface | N::FirstRun),
        // The conversation home asks the assistant (the dock's cards and
        // buttons), opens apps and windows, and has its own namespace.
        Surface::Home => matches!(
            ns,
            N::Surface | N::Shell | N::Agent | N::Apps | N::Windows | N::Home
        ),
        // The teach layer only says it is ready: its marks come from the
        // host, and it asks for nothing.
        Surface::Teach => matches!(ns, N::Surface),
        Surface::TestPage => matches!(ns, N::Surface),
    }
}
