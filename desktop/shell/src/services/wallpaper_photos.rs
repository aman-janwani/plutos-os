//! The photos Settings keeps for the wallpaper, as the shell reads them.
//!
//! They live in `~/.local/share/pikko/wallpapers/<sha256>.jpg` (Settings,
//! Appearance, copies and names them). The shell reads only names of that
//! shape ([`is_photo_name`]) that are plain files in that folder, so a
//! setting can never make it read some other path. A photo is decoded
//! straight to the size the screen needs, drawn once, and freed: only the
//! finished pixels stay (the wallpaper surface keeps them, as for a
//! bundled picture).

use std::path::PathBuf;

use gtk4::gdk_pixbuf::Pixbuf;
use gtk4::{gio, glib};
use pikko_shell_core::wallpaper::cover_offset;
use pikko_syscore::wallpaper::{MAX_PHOTO_PIXELS, is_photo_name, list_photos};

/// The folder the photos are in.
pub fn dir() -> PathBuf {
    glib::user_data_dir().join("pikko").join("wallpapers")
}

/// The kept photos' names, in name order (the slideshow's order).
pub fn list() -> Vec<String> {
    list_photos(&dir())
}

/// The file behind `name`: only a host-issued name, only a plain file (a
/// link is not followed).
pub fn path_of(name: &str) -> Option<PathBuf> {
    if !is_photo_name(name) {
        return None;
    }
    let path = dir().join(name);
    std::fs::symlink_metadata(&path)
        .ok()?
        .is_file()
        .then_some(path)
}

/// Photo `name` as `w`x`h` pixels, scaled to cover and centred (the edges
/// that don't fit are cut): premultiplied BGRA, and the row stride. `None`
/// when the photo is missing, is not a plain kept photo, is over 40
/// megapixels or can't be read. Takes a moment: not for the main thread.
pub fn render_cover(name: &str, w: u32, h: u32) -> Option<(glib::Bytes, usize)> {
    let path = path_of(name)?;
    let (_, pw, ph) = Pixbuf::file_info(&path)?;
    let size = (u32::try_from(pw).ok()?, u32::try_from(ph).ok()?);
    let (tw, th) = cover_size(size, (w, h))?;
    // Decoded at the size it is shown, not at the file's.
    let pixbuf = Pixbuf::from_file_at_scale(&path, tw, th, false).ok()?;
    cut(&pixbuf, (w, h), (0.5, 0.5))
}

/// The same for a picture in memory of `size`, keeping the spot `at` in view.
pub fn render_bytes(
    data: &'static [u8],
    size: (u32, u32),
    at: (f64, f64),
    w: u32,
    h: u32,
) -> Option<(glib::Bytes, usize)> {
    let (tw, th) = cover_size(size, (w, h))?;
    let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_static(data));
    let pixbuf =
        Pixbuf::from_stream_at_scale(&stream, tw, th, false, gio::Cancellable::NONE).ok()?;
    cut(&pixbuf, (w, h), at)
}

/// The size at which a picture of `size` covers `room`.
fn cover_size(size: (u32, u32), room: (u32, u32)) -> Option<(i32, i32)> {
    let (pw, ph) = size;
    if pw == 0 || ph == 0 || u64::from(pw) * u64::from(ph) > MAX_PHOTO_PIXELS {
        return None;
    }
    let scale = (f64::from(room.0) / f64::from(pw)).max(f64::from(room.1) / f64::from(ph));
    let side = |n: u32| (f64::from(n) * scale).ceil().max(1.0) as i32;
    Some((side(pw), side(ph)))
}

/// The part of `pixbuf` that shows in `room`, as premultiplied BGRA.
fn cut(pixbuf: &Pixbuf, room: (u32, u32), at: (f64, f64)) -> Option<(glib::Bytes, usize)> {
    let have = (
        u32::try_from(pixbuf.width()).ok()?,
        u32::try_from(pixbuf.height()).ok()?,
    );
    if have.0 < room.0 || have.1 < room.1 || pixbuf.bits_per_sample() != 8 {
        return None;
    }
    let (x, y) = cover_offset(have, room, at);
    let (w, h) = (usize::try_from(room.0).ok()?, usize::try_from(room.1).ok()?);
    let (x, y) = (usize::try_from(x).ok()?, usize::try_from(y).ok()?);
    let channels = usize::try_from(pixbuf.n_channels()).ok()?;
    let row = usize::try_from(pixbuf.rowstride()).ok()?;
    let src = pixbuf.read_pixel_bytes();
    let mut out = vec![0_u8; w * h * 4];
    for (n, line) in out.chunks_exact_mut(w * 4).enumerate() {
        let start = (y + n) * row + x * channels;
        let from = src.get(start..start + w * channels)?;
        for (d, s) in line.chunks_exact_mut(4).zip(from.chunks_exact(channels)) {
            let a = s.get(3).copied().unwrap_or(255);
            let by = |v: u8| ((u16::from(v) * u16::from(a) + 127) / 255) as u8;
            d.copy_from_slice(&[by(s[2]), by(s[1]), by(s[0]), a]);
        }
    }
    Some((glib::Bytes::from_owned(out), w * 4))
}
