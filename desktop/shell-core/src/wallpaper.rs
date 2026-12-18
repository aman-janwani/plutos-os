//! The wallpaper choice (design 9.2.1), the parts that need no GTK: one
//! of the four bundled wallpapers for every screen (the GSettings key
//! `wallpaper`) or for one screen (its connector in
//! `wallpaper-per-output`), and what the wallpaper picker shows.

use std::collections::BTreeMap;

use pikko_bridge::WallpaperScreen;

use crate::outputs::NOT_CONNECTED;

/// The wallpapers shipped with Pikko (`desktop/session/data/wallpapers`),
/// in the picker's order.
pub const WALLPAPERS: [&str; 4] = ["sunrise", "dawn", "night", "monsoon"];
/// The wallpaper when nothing valid is chosen.
pub const DEFAULT_WALLPAPER: &str = "sunrise";
/// A `wallpaper_set` naming anything but a bundled wallpaper.
pub const UNKNOWN_WALLPAPER: &str = "That isn't one of Plutos's wallpapers.";

/// `name` as one of [`WALLPAPERS`], exactly (no other spelling).
pub fn bundled(name: &str) -> Option<&'static str> {
    WALLPAPERS.iter().find(|n| **n == name).copied()
}

/// The wallpaper `output` shows: its own choice, else the default, else
/// sunrise (a name that isn't bundled counts as no choice).
pub fn effective(
    default: &str,
    per_output: &BTreeMap<String, String>,
    output: &str,
) -> &'static str {
    per_output
        .get(output)
        .and_then(|n| bundled(n))
        .or_else(|| bundled(default))
        .unwrap_or(DEFAULT_WALLPAPER)
}

/// The wallpaper is drawn this much wider than the screen (logical pixels),
/// so it can drift by that much and never show an edge.
pub const DRIFT: u32 = 18;
/// One way across takes this long; the same back.
const DRIFT_SECONDS: f64 = 36.0;

/// How far the picture has moved to the left after drifting for `seconds`:
/// from the middle of its room, slowing at each end, always in `0..=DRIFT`.
pub fn drift_at(seconds: f64) -> f64 {
    let half = f64::from(DRIFT) / 2.0;
    half + half * (seconds / DRIFT_SECONDS * std::f64::consts::PI).sin()
}

/// Which part of a picture of `size` shows in `room`, once it is scaled to
/// cover it: the left and top edge of that part, in scaled pixels. `at` is
/// the spot to keep in view, as parts of the width and the height: (0.5, 0.5)
/// cuts both sides alike.
pub fn cover_offset(size: (u32, u32), room: (u32, u32), at: (f64, f64)) -> (u32, u32) {
    let cut = |have: u32, want: u32, at: f64| {
        (f64::from(have.saturating_sub(want)) * at.clamp(0.0, 1.0)).round() as u32
    };
    (cut(size.0, room.0, at.0), cut(size.1, room.1, at.1))
}

/// What to write after a choice: the new default (`None`: unchanged) and
/// the whole new `wallpaper-per-output`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WallpaperChoice {
    pub default: Option<&'static str>,
    pub per_output: BTreeMap<String, String>,
}

/// The picker's choice of `name` for `output` (a screen plugged in now,
/// one of `connected`), or, with no screen named, for every screen: the
/// default changes and the screens plugged in now drop a choice of their
/// own (screens not plugged in keep theirs).
pub fn choose(
    name: &str,
    output: Option<&str>,
    connected: &[String],
    per_output: &BTreeMap<String, String>,
) -> Result<WallpaperChoice, &'static str> {
    let name = bundled(name).ok_or(UNKNOWN_WALLPAPER)?;
    let mut per_output = per_output.clone();
    match output {
        Some(output) => {
            if !connected.iter().any(|c| c == output) {
                return Err(NOT_CONNECTED);
            }
            per_output.insert(output.to_owned(), name.to_owned());
            Ok(WallpaperChoice {
                default: None,
                per_output,
            })
        }
        None => {
            per_output.retain(|k, _| !connected.contains(k));
            Ok(WallpaperChoice {
                default: Some(name),
                per_output,
            })
        }
    }
}

/// The picker's screens: each `(connector, label)` with the wallpaper it
/// shows now.
pub fn picker_screens(
    screens: &[(String, String)],
    default: &str,
    per_output: &BTreeMap<String, String>,
) -> Vec<WallpaperScreen> {
    screens
        .iter()
        .map(|(output, label)| WallpaperScreen {
            output: output.clone(),
            label: label.clone(),
            current: effective(default, per_output, output).to_owned(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_drift_stays_inside_its_room_and_starts_in_the_middle() {
        let room = f64::from(DRIFT);
        assert!((drift_at(0.0) - room / 2.0).abs() < 1e-9);
        for s in 0..1000 {
            let x = drift_at(f64::from(s) * 0.37);
            assert!((0.0..=room).contains(&x), "{x}");
            // Never a jump: at most a pixel a second.
            assert!((drift_at(f64::from(s) * 0.37 + 0.1) - x).abs() < 0.1);
        }
    }

    #[test]
    fn a_crop_keeps_the_spot_in_view() {
        // 16:9 picture on a 4:3 screen: the cut is from the sides.
        assert_eq!(cover_offset((1600, 900), (1200, 900), (0.5, 0.5)), (200, 0));
        assert_eq!(
            cover_offset((1600, 900), (1200, 900), (0.78, 0.45)),
            (312, 0)
        );
        // An ultra-wide screen: from the top and the bottom.
        assert_eq!(
            cover_offset((2560, 1440), (2560, 1080), (0.78, 0.45)),
            (0, 162)
        );
        // Never past the picture.
        assert_eq!(cover_offset((100, 100), (100, 100), (0.78, 0.45)), (0, 0));
        assert_eq!(cover_offset((100, 100), (200, 50), (9.0, -1.0)), (0, 0));
    }
}
