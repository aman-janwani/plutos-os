//! Hides secrets in a screen image before it leaves the computer.

use std::io::Cursor;

use image::{ImageFormat, Rgba};

use super::action::{Element, Rect};
use super::helper::Capture;
use super::rules::NeverShow;

/// Apps whose windows are notification banners: always blacked out.
pub const NOTIFICATION_OWNERS: &[&str] =
    &["com.apple.notificationcenterui", "org.pikkoos.shell.banner"];

/// True when `bundle` is one of the banner owners (any capitals).
pub fn is_notification_owner(bundle: &str) -> bool {
    NOTIFICATION_OWNERS
        .iter()
        .any(|o| o.eq_ignore_ascii_case(bundle))
}

/// True for what is always blacked out: password boxes, never-show windows
/// and notification banners.
pub fn must_hide(e: &Element, never_show: &NeverShow) -> bool {
    e.secure
        || e.role == "AXSecureTextField"
        || is_notification_owner(&e.app_bundle)
        || never_show.hides(e)
}

/// Pixel corners with the smaller one first, or None if they aren't finite.
fn to_pixels(r: &Rect, cap: &Capture) -> Option<(f64, f64, f64, f64)> {
    let ax = (r.x - cap.origin.x) * cap.scale;
    let ay = (r.y - cap.origin.y) * cap.scale;
    let bx = (r.x + r.width - cap.origin.x) * cap.scale;
    let by = (r.y + r.height - cap.origin.y) * cap.scale;
    [ax, ay, bx, by]
        .iter()
        .all(|v| v.is_finite())
        .then(|| (ax.min(bx), ay.min(by), ax.max(bx), ay.max(by)))
}

/// Returns the image as PNG with black boxes over password boxes, never-show
/// windows and notification banners.
///
/// An empty result means it failed, so send nothing: the image couldn't be
/// read, or a box that must be hidden has a frame that can't be placed.
pub fn redact(capture: &Capture, elements: &[Element], never_show: &NeverShow) -> Vec<u8> {
    let Some(img) = redact_image(capture, elements, never_show) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    match img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png) {
        Ok(()) => out,
        Err(_) => Vec::new(),
    }
}

/// The picture with the same black boxes as [`redact`], or `None` when it
/// failed (then send nothing). `redact` and the phone's snapshot both go
/// through this, so what a phone is shown is what the model is shown.
pub fn redact_image(
    capture: &Capture,
    elements: &[Element],
    never_show: &NeverShow,
) -> Option<image::RgbaImage> {
    let img = image::load_from_memory_with_format(&capture.png, ImageFormat::Png).ok()?;
    let mut img = img.to_rgba8();
    let (w, h) = (img.width() as f64, img.height() as f64);
    for e in elements.iter().filter(|e| must_hide(e, never_show)) {
        let (x0, y0, x1, y1) = to_pixels(&e.frame, capture)?;
        // Round outward so the box never leaves an edge uncovered.
        let (x0, y0) = (
            x0.floor().clamp(0.0, w) as u32,
            y0.floor().clamp(0.0, h) as u32,
        );
        let (x1, y1) = (
            x1.ceil().clamp(0.0, w) as u32,
            y1.ceil().clamp(0.0, h) as u32,
        );
        for y in y0..y1 {
            for x in x0..x1 {
                img.put_pixel(x, y, Rgba([0, 0, 0, 255]));
            }
        }
    }
    Some(img)
}

/// What a risky step would press, for this computer's approval card (Task
/// 36): `area` (in screen points) cut from the picture after the same black
/// boxes as [`redact`]. `None` when that failed or `area` is off the
/// picture (then the card shows no picture).
pub fn crop_redacted(
    capture: &Capture,
    elements: &[Element],
    never_show: &NeverShow,
    area: &Rect,
) -> Option<image::RgbaImage> {
    let img = redact_image(capture, elements, never_show)?;
    let (w, h) = (img.width() as f64, img.height() as f64);
    let (x0, y0, x1, y1) = to_pixels(area, capture)?;
    let (x0, y0) = (
        x0.floor().clamp(0.0, w) as u32,
        y0.floor().clamp(0.0, h) as u32,
    );
    let (x1, y1) = (
        x1.ceil().clamp(0.0, w) as u32,
        y1.ceil().clamp(0.0, h) as u32,
    );
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(image::imageops::crop_imm(&img, x0, y0, x1 - x0, y1 - y0).to_image())
}

/// The largest picture an approval card shows, in pixels, and as a PNG.
pub const CARD_MAX_WIDTH: u32 = 480;
pub const CARD_MAX_HEIGHT: u32 = 240;
pub const CARD_MAX_BYTES: usize = 192 * 1024;

/// A card's picture as a PNG, shrunk (never grown) to fit
/// [`CARD_MAX_WIDTH`] by [`CARD_MAX_HEIGHT`]. `None` if it can't be made or
/// is still bigger than [`CARD_MAX_BYTES`].
pub fn card_png(img: &image::RgbaImage) -> Option<Vec<u8>> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let scale = (f64::from(CARD_MAX_WIDTH) / f64::from(w))
        .min(f64::from(CARD_MAX_HEIGHT) / f64::from(h))
        .min(1.0);
    let small = if scale < 1.0 {
        let nw = ((f64::from(w) * scale).round() as u32).max(1);
        let nh = ((f64::from(h) * scale).round() as u32).max(1);
        image::imageops::resize(img, nw, nh, image::imageops::FilterType::Triangle)
    } else {
        img.clone()
    };
    let mut out = Vec::new();
    small
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .ok()?;
    (out.len() <= CARD_MAX_BYTES).then_some(out)
}

/// The picture the label check reads: small text grown (up to 4 times,
/// whole steps) to about 64 pixels high, where it reads best. As a PNG.
pub fn ocr_png(img: &image::RgbaImage) -> Option<Vec<u8>> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let k = (64u32.div_ceil(h)).clamp(1, 4);
    let big = if k > 1 {
        image::imageops::resize(img, w * k, h * k, image::imageops::FilterType::Triangle)
    } else {
        img.clone()
    };
    let mut out = Vec::new();
    big.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .ok()?;
    Some(out)
}

/// The width a phone's picture is shrunk to, and its JPEG quality.
pub const SNAPSHOT_WIDTH: u32 = 720;
pub const SNAPSHOT_QUALITY: u8 = 60;

/// Shrinks a redacted picture to [`SNAPSHOT_WIDTH`] wide (never larger than
/// it is) and encodes it as a JPEG at [`SNAPSHOT_QUALITY`]. Returns the bytes
/// and the size in pixels, or `None` if it can't be done.
pub fn to_snapshot_jpeg(img: &image::RgbaImage) -> Option<(Vec<u8>, u32, u32)> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let nw = w.min(SNAPSHOT_WIDTH);
    let nh = ((h as u64 * nw as u64) / w as u64).max(1) as u32;
    let small = if nw == w {
        img.clone()
    } else {
        image::imageops::resize(img, nw, nh, image::imageops::FilterType::Triangle)
    };
    // A JPEG has no transparency: flatten it.
    let rgb = image::DynamicImage::ImageRgba8(small).to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, SNAPSHOT_QUALITY)
        .encode_image(&rgb)
        .ok()?;
    Some((out, nw, nh))
}
