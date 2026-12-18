//! The Apps grid, drawn as the launchpad (boards LaunchAll and LaunchFind):
//! every app in sections over the wallpaper, opened by the dock's All apps
//! button or the command bar's "Apps". A panel ([`super::panel`]) on the
//! screen in use, page `pikko://shell/appsgrid/`. Its view is freed as soon
//! as it closes (0 at rest): `panel::frees_at_once`.
//!
//! - "Built in": the apps Pikko ships (`X-Pikko-Builtin=true` entries).
//!   "Made by you" and "From the web" show only when they have apps (agentd
//!   phase 2).
//! - Open starts the app (`AppsLaunch`); each tile's pin switch writes
//!   `pinned-apps`, which the dock follows. Only made and web apps can be
//!   removed, and the page asks first.
//! - Typing in its search pill finds apps by name on the page itself; Return
//!   opens the first one found (`AppsLaunch`). Nothing is sent while typing.
//! - "Get more apps" shows only when the App Store is installed.
//!
//! App names are outside text: plain and short from the host, text nodes
//! only on the page ([`crate::services::appsource`]).

/// The layer-shell namespace of the Apps grid.
pub const NAMESPACE: &str = "pikko-appsgrid";
