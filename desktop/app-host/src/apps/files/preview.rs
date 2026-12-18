//! The preview pane: the start of a text file, or a small PNG of a picture.
//!
//! Text is the first 4 KB, as UTF-8 only until the Viewer's decoder rules
//! (Task 22) apply here. A picture is decoded on a worker thread, scaled so
//! neither side is over 512 px (never enlarged) and kept in memory; the page
//! shows it from `pikko://app/files/thumb/<token>`, which the host serves from
//! that memory and nowhere else. A file over 50 MB or over 100 megapixels is
//! not decoded at all.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::path::Path;
use std::rc::Rc;

use gtk4::gdk_pixbuf::Pixbuf;
use gtk4::{gio, glib};
use pikko_app_bridge::Preview;
use pikko_apps_core::files::{Kind, display_name, kind_of};
use pikko_web_host::scheme::Dynamic;

use super::ops::content_type;
use super::zip::ZIP;
use super::{Files, Via, resolve};
use crate::backend::AppCtx;

/// The text a preview shows, in bytes.
pub const TEXT_HEAD_BYTES: usize = 4096;
/// The longest side of a thumbnail.
pub const MAX_SIDE: i32 = 512;
/// A picture file over this is not previewed.
pub const MAX_IMAGE_BYTES: u64 = 50 * 1024 * 1024;
/// A picture over this many pixels is not previewed.
pub const MAX_PIXELS: i64 = 100_000_000;
/// Thumbnails kept (the oldest go first), and their total size.
const MAX_THUMBS: usize = 32;
const MAX_THUMB_BYTES: usize = 16 * 1024 * 1024;

const TOO_BIG: &str = "Too big to preview";

/// The PNGs the page may load, by the token of the file they show.
#[derive(Default)]
pub struct Thumbs {
    order: VecDeque<String>,
    png: HashMap<String, Vec<u8>>,
    bytes: usize,
}

impl Thumbs {
    fn put(&mut self, token: &str, png: Vec<u8>) {
        if let Some(old) = self.png.remove(token) {
            self.bytes -= old.len();
            self.order.retain(|t| t != token);
        }
        self.bytes += png.len();
        self.png.insert(token.to_owned(), png);
        self.order.push_back(token.to_owned());
        while (self.order.len() > MAX_THUMBS || self.bytes > MAX_THUMB_BYTES)
            && self.order.len() > 1
        {
            if let Some(oldest) = self.order.pop_front()
                && let Some(old) = self.png.remove(&oldest)
            {
                self.bytes -= old.len();
            }
        }
    }

    fn get(&self, token: &str) -> Option<&[u8]> {
        self.png.get(token).map(Vec::as_slice)
    }
}

/// Serves `files/thumb/<token>` from memory; every other key is not found.
pub fn dynamic(thumbs: Rc<RefCell<Thumbs>>) -> Dynamic {
    Rc::new(move |key| {
        let token = key.strip_prefix("files/thumb/")?;
        let t = thumbs.borrow();
        let png = t.get(token)?;
        Some((glib::Bytes::from(png), "image/png".to_owned()))
    })
}

fn none(reason: &str) -> Preview {
    Preview::None {
        reason: reason.to_owned(),
    }
}

pub async fn preview(files: &Files, ctx: &AppCtx, token: &str) -> Result<Preview, String> {
    let p = resolve(ctx, token, Via::Target)?;
    let md = std::fs::metadata(&p).map_err(|e| super::ops::io_words(&e))?;
    if md.is_dir() {
        return Ok(none("Open the folder to see what's in it."));
    }
    if !md.is_file() {
        return Ok(none("There's no preview for this."));
    }
    let name = p.file_name().map(display_name).unwrap_or_default();
    let ct = content_type(&p).await;
    if ct.as_deref() == Some(ZIP) {
        return Ok(Preview::Zip);
    }
    let kind = kind_of(&name, ct.as_deref());
    let texty = kind == Kind::Text || ct.as_deref().is_some_and(|c| c.starts_with("text/"));
    if kind == Kind::Image {
        return image(files, &p, md.len(), token).await;
    }
    if texty {
        return Ok(text(&p));
    }
    Ok(none("There's no preview for this kind of file."))
}

/// The first 4 KB of a regular file as text, or why not.
fn text(p: &Path) -> Preview {
    let Ok(file) = std::fs::File::open(p) else {
        return none("I can't read that file.");
    };
    let mut buf = Vec::with_capacity(TEXT_HEAD_BYTES);
    if file
        .take(TEXT_HEAD_BYTES as u64)
        .read_to_end(&mut buf)
        .is_err()
    {
        return none("I can't read that file.");
    }
    if buf.contains(&0) {
        return none("This isn't plain text.");
    }
    match std::str::from_utf8(&buf) {
        Ok(s) => Preview::Text { head: s.to_owned() },
        // Cut in the middle of a character by the 4 KB limit: fine.
        Err(e) if e.error_len().is_none() => Preview::Text {
            head: String::from_utf8_lossy(&buf[..e.valid_up_to()]).into_owned(),
        },
        Err(_) => none("This isn't plain text I can show."),
    }
}

async fn image(files: &Files, p: &Path, len: u64, token: &str) -> Result<Preview, String> {
    if len > MAX_IMAGE_BYTES {
        return Ok(none(TOO_BIG));
    }
    // The header only: no pixels are decoded to learn the size.
    let Some((_, w, h)) = Pixbuf::file_info(p) else {
        return Ok(none("There's no preview for this picture."));
    };
    if w <= 0 || h <= 0 || i64::from(w) * i64::from(h) > MAX_PIXELS {
        return Ok(none(TOO_BIG));
    }
    let longest = w.max(h);
    let (tw, th) = if longest > MAX_SIDE {
        let scale = |side: i32| {
            ((i64::from(side) * i64::from(MAX_SIDE)) / i64::from(longest)).max(1) as i32
        };
        (scale(w), scale(h))
    } else {
        (w, h)
    };
    let path = p.to_path_buf();
    let png = gio::spawn_blocking(move || -> Option<Vec<u8>> {
        let pb = Pixbuf::from_file_at_scale(&path, tw, th, false).ok()?;
        pb.save_to_bufferv("png", &[]).ok()
    })
    .await
    .ok()
    .flatten();
    let Some(png) = png else {
        return Ok(none("There's no preview for this picture."));
    };
    files.thumbs.borrow_mut().put(token, png);
    Ok(Preview::Image {
        thumb: format!("pikko://app/files/thumb/{token}"),
    })
}
