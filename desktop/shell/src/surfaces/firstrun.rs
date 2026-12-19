//! First-run's surfaces and view (design 9.1.4, R15, R18).
//!
//! - The page: a layer overlay surface on the main output, keyboard
//!   Exclusive, namespace `pikko-first-run`, holding the page and the native
//!   key field.
//! - The covers: on every other output a native wallpaper cover, namespace
//!   `pikko-first-run-cover`, no web view, no keyboard, so no screen shows
//!   the desktop before first-run is over.
//! - The view: what the page shows, built from the saved state. It never
//!   carries the key.

use std::path::Path;

use gtk4::gdk;
use gtk4_layer_shell::{KeyboardMode, Layer};
use pikko_bridge::{AiPlaces, BringView, FirstRunStep, FirstRunView};
use pikko_signin_core::firstrun::{
    self, AiPlaces as CoreAiPlaces, Availability, FirstRunState, FirstRunStep as CoreStep,
};
use pikko_web_host::layer::{Edges, LayerSpec};

/// The page's layer-shell namespace.
pub const NAMESPACE: &str = "pikko-first-run";
/// The covers' layer-shell namespace.
pub const COVER_NAMESPACE: &str = "pikko-first-run-cover";

/// The Model screen's words: information only, no request is made.
pub const MODEL_NOTE: &str = "The on-device model arrives in an update. Plutos works without it.";
/// The chip the dock shows once the screens are over.
pub const TOUR_CHIP: &str = "Try: make the text bigger";
/// Where the importer lives; the Bring over screen exists only with it.
pub const IMPORTER: &str = "/usr/libexec/pikko/pikko-import";

/// The monthly limits the page may choose, in dollars, and the one that
/// applies when none is chosen.
pub const CAPS: [u32; 3] = [2, 5, 10];
pub const DEFAULT_CAP: u32 = 5;

/// The page covers `monitor` and holds the keyboard until it is over.
pub fn spec(monitor: &gdk::Monitor) -> LayerSpec {
    LayerSpec {
        layer: Layer::Overlay,
        anchors: Edges::ALL,
        exclusive: -1,
        keyboard: KeyboardMode::Exclusive,
        monitor: Some(monitor.clone()),
        namespace: NAMESPACE,
    }
}

/// What this computer offers the screens.
pub fn availability() -> Availability {
    Availability {
        importer: Path::new(IMPORTER).exists(),
    }
}

pub fn step_to_bridge(s: CoreStep) -> FirstRunStep {
    match s {
        CoreStep::Where => FirstRunStep::Where,
        CoreStep::Key => FirstRunStep::Key,
        CoreStep::Model => FirstRunStep::Model,
        CoreStep::Privacy => FirstRunStep::Privacy,
        CoreStep::BringOver => FirstRunStep::BringOver,
    }
}

pub fn places_to_core(p: AiPlaces) -> CoreAiPlaces {
    match p {
        AiPlaces::DeviceOnly => CoreAiPlaces::DeviceOnly,
        AiPlaces::DeviceAndCloud => CoreAiPlaces::DeviceAndCloud,
    }
}

fn places_to_bridge(p: CoreAiPlaces) -> AiPlaces {
    match p {
        CoreAiPlaces::DeviceOnly => AiPlaces::DeviceOnly,
        CoreAiPlaces::DeviceAndCloud => AiPlaces::DeviceAndCloud,
    }
}

/// What the page shows for `state`. `time_zone` is timedated's, read-only;
/// `bring` is Bring things over's; `error` is the words of the last refusal.
pub fn view(
    state: &FirstRunState,
    time_zone: &str,
    bring: &BringView,
    error: Option<String>,
) -> FirstRunView {
    let availability = availability();
    let steps = firstrun::steps(&availability, state.places);
    let index = steps.iter().position(|s| *s == state.step).unwrap_or(0);
    FirstRunView {
        step: step_to_bridge(state.step),
        steps: steps.into_iter().map(step_to_bridge).collect(),
        index: u32::try_from(index).unwrap_or(0),
        places: state.places.map(places_to_bridge),
        key_saved: state.key_saved,
        cap_usd: Some(state.cap_usd.unwrap_or(DEFAULT_CAP)),
        model_note: MODEL_NOTE.to_owned(),
        location: state.location_for_weather,
        time_zone: time_zone.to_owned(),
        importer: availability.importer,
        bring: bring.clone(),
        error,
    }
}
