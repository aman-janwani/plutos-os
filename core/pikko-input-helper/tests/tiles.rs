//! Damage tiles and canvas sessions (PAP Task 35): a canvas's picture is cut
//! into `tile_px` square tiles, only damage on the canvas makes a copy due,
//! copies are capped at `canvas_fps` a second and stop while nothing
//! changes, and secure parts are black before anything is kept. The helper
//! is a binary crate, so the modules are included from `src/`.
#![allow(dead_code, unused_imports)]

#[path = "../src/logic.rs"]
mod logic;
#[path = "../src/pap/mod.rs"]
mod pap;
#[path = "support/pikko_mods.rs"]
mod pikko;
#[path = "../src/walk.rs"]
mod walk;

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use pap::canvas::{CanvasConfig, CanvasSession, Canvases, Due, canvas_in, secure_bounds};
use pap_tree::{Mirror, Node, RectI, Role, States};
use pikko::layout::{BlackOut, RgbaFrame, Shown};
use pikko::tiles::{self, PxRect, TileId};
use pikko_agent::computer::pap::PapConfig;

fn ids(v: &[(u32, u32)]) -> BTreeSet<TileId> {
    v.iter().map(|&(col, row)| TileId { col, row }).collect()
}

/// A screen picture of `w` by `h`, one colour.
fn screen(w: u32, h: u32, rgba: [u8; 4]) -> RgbaFrame {
    RgbaFrame {
        width: w,
        height: h,
        rgba: rgba.repeat(w as usize * h as usize),
    }
}

fn paint(f: &mut RgbaFrame, r: PxRect, rgba: [u8; 4]) {
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            let i = (y * f.width + x) as usize * 4;
            f.rgba[i..i + 4].copy_from_slice(&rgba);
        }
    }
}

fn px(f: &RgbaFrame, x: u32, y: u32) -> [u8; 4] {
    let i = (y * f.width + x) as usize * 4;
    f.rgba[i..i + 4].try_into().unwrap()
}

/// The black-out of a picture nothing covers and no focus rule blacks.
fn seen() -> BlackOut {
    BlackOut {
        all_black: false,
        over: vec![],
    }
}

const BLUE: [u8; 4] = [0, 0, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];

fn cfg(tile_px: u16, fps: u8) -> CanvasConfig {
    CanvasConfig::of(&PapConfig {
        tile_px,
        canvas_fps: fps,
        ..PapConfig::default()
    })
}

#[test]
fn damage_maps_to_64px_tiles() {
    // The default `[pap] tile_px` is 64 (F50).
    let t = CanvasConfig::default().tile_px;
    assert_eq!(t, 64);
    // One pixel touches one tile; a rect over a tile edge touches both.
    assert_eq!(
        tiles::tiles_touching(&[PxRect::new(70, 10, 1, 1)], 640, 480, t),
        ids(&[(1, 0)])
    );
    assert_eq!(
        tiles::tiles_touching(&[PxRect::new(60, 60, 10, 10)], 640, 480, t),
        ids(&[(0, 0), (1, 0), (0, 1), (1, 1)])
    );
    // Exactly one tile, edge to edge.
    assert_eq!(
        tiles::tiles_touching(&[PxRect::new(64, 128, 64, 64)], 640, 480, t),
        ids(&[(1, 2)])
    );
    // Damage outside the picture touches nothing; across its edge, only
    // the tiles inside.
    assert!(tiles::tiles_touching(&[PxRect::new(700, 10, 5, 5)], 640, 480, t).is_empty());
    assert_eq!(
        tiles::tiles_touching(&[PxRect::new(630, 470, 50, 50)], 640, 480, t),
        ids(&[(9, 7)])
    );
    // The edge tiles are cut to the picture: 640x480 is 10 by 8 tiles, the
    // last row 32 high.
    assert_eq!(tiles::all_tiles(640, 480, t).len(), 80);
    assert_eq!(
        tiles::tile_rect(TileId { col: 9, row: 7 }, t, 640, 480),
        Some(PxRect::new(576, 448, 64, 32))
    );
    assert_eq!(
        tiles::tile_rect(TileId { col: 10, row: 0 }, t, 640, 480),
        None
    );
}

#[test]
fn tile_size_follows_tile_px() {
    let c = cfg(32, 5);
    assert_eq!(c.tile_px, 32);
    assert_eq!(
        tiles::tiles_touching(&[PxRect::new(40, 0, 1, 1)], 640, 480, c.tile_px),
        ids(&[(1, 0)])
    );
    assert_eq!(tiles::all_tiles(640, 480, c.tile_px).len(), 20 * 15);
    // A session cuts its canvas the same way: the first copy sends every
    // tile, each 32 px square.
    let mut s = CanvasSession::new(PxRect::new(0, 0, 128, 64), c, vec![]);
    let sent = s
        .take(&screen(640, 480, BLUE), &[], Instant::now(), seen())
        .expect("the canvas is in the picture");
    assert_eq!(sent.len(), 4 * 2);
    assert!(sent.iter().all(|t| t.rect.w == 32 && t.rect.h == 32));
}

#[test]
fn unchanged_tiles_are_not_resent() {
    let area = PxRect::new(100, 50, 256, 128);
    let mut s = CanvasSession::new(area, cfg(64, 5), vec![]);
    let t0 = Instant::now();
    let mut pic = screen(640, 480, BLUE);
    assert_eq!(
        s.take(&pic, &[], t0, seen()).unwrap().len(),
        4 * 2,
        "all, the first time"
    );
    // A change inside one tile of the canvas (its tile 1,1), and one off it.
    paint(&mut pic, PxRect::new(100 + 70, 50 + 70, 10, 10), RED);
    paint(&mut pic, PxRect::new(10, 10, 20, 20), RED);
    s.damage(&[PxRect::new(170, 120, 10, 10), PxRect::new(10, 10, 20, 20)]);
    let sent = s
        .take(&pic, &[], t0 + Duration::from_secs(1), seen())
        .unwrap();
    assert_eq!(
        sent.iter().map(|t| t.id).collect::<Vec<_>>(),
        vec![TileId { col: 1, row: 1 }],
        "only the tile that changed"
    );
    assert_eq!(sent[0].rect, PxRect::new(64, 64, 64, 64));
    // Damage that changed nothing on the canvas sends nothing.
    s.damage(&[area]);
    assert!(
        s.take(&pic, &[], t0 + Duration::from_secs(2), seen())
            .unwrap()
            .is_empty()
    );
    // The kept picture is the canvas alone, the change in it.
    let kept = s.kept().unwrap();
    assert_eq!((kept.width, kept.height), (256, 128));
    assert_eq!(px(kept, 75, 75), RED);
    assert_eq!(px(kept, 5, 5), BLUE);
}

#[test]
fn secure_rect_tiles_are_black() {
    let area = PxRect::new(100, 100, 256, 192);
    let mut s = CanvasSession::new(area, cfg(64, 5), vec![]);
    // A password box at 164,164 (screen picture), 64x64: the canvas's tile 1,1.
    let secure = [PxRect::new(164, 164, 64, 64), PxRect::new(0, 0, 50, 50)];
    s.take(&screen(640, 480, BLUE), &secure, Instant::now(), seen())
        .unwrap();
    let kept = s.kept().unwrap();
    let black = tiles::tile_hash(&screen(64, 64, BLACK), &PxRect::new(0, 0, 64, 64));
    let tile = PxRect::new(64, 64, 64, 64);
    assert_eq!(
        tiles::tile_hash(kept, &tile),
        black,
        "the secure tile is black"
    );
    for (x, y) in [(64, 64), (127, 127), (100, 90)] {
        assert_eq!(px(kept, x, y), BLACK);
    }
    assert_eq!(px(kept, 63, 63), BLUE, "the rest shows");
    assert_eq!(px(kept, 128, 64), BLUE);
    // What the secure part shows never changes the tile: it stays black.
    let mut pic = screen(640, 480, BLUE);
    paint(&mut pic, PxRect::new(170, 170, 20, 20), RED);
    s.damage(&[PxRect::new(170, 170, 20, 20)]);
    let sent = s
        .take(
            &pic,
            &secure,
            Instant::now() + Duration::from_secs(1),
            seen(),
        )
        .unwrap();
    assert!(sent.is_empty(), "{sent:?}");
}

#[test]
fn rate_never_exceeds_cap() {
    // A fake clock: 100 damage events in one second, the cap 5 a second.
    let area = PxRect::new(0, 0, 320, 240);
    let mut s = CanvasSession::new(area, cfg(64, 5), vec![]);
    let t0 = Instant::now();
    let mut pic = screen(640, 480, BLUE);
    let mut copies = 0;
    for i in 0..100u32 {
        let now = t0 + Duration::from_millis(u64::from(i) * 10);
        paint(
            &mut pic,
            PxRect::new(i % 300, 10, 4, 4),
            [i as u8, 0, 0, 255],
        );
        s.damage(&[PxRect::new(i % 300, 10, 4, 4)]);
        match s.due(now) {
            Due::Now => {
                s.take(&pic, &[], now, seen()).unwrap();
                copies += 1;
            }
            Due::Wait(d) => assert!(d <= Duration::from_millis(200), "{d:?}"),
            Due::Idle => panic!("there was damage"),
        }
    }
    assert!(copies <= 5, "{copies} copies");
    assert_eq!(copies, 5, "one each 200 ms");
    assert_eq!(s.copies(), 5);
    // Another cap: 2 a second.
    let mut s = CanvasSession::new(area, cfg(64, 2), vec![]);
    let mut copies = 0;
    for i in 0..100u32 {
        let now = t0 + Duration::from_millis(u64::from(i) * 10);
        s.damage(&[PxRect::new(5, 5, 1, 1)]);
        if s.due(now) == Due::Now {
            s.take(&pic, &[], now, seen()).unwrap();
            copies += 1;
        }
    }
    assert_eq!(copies, 2);
}

#[test]
fn idle_canvas_captures_nothing() {
    let area = PxRect::new(0, 0, 320, 240);
    let mut s = CanvasSession::new(area, cfg(64, 5), vec![]);
    let t0 = Instant::now();
    let pic = screen(640, 480, BLUE);
    // The first look takes a copy: there is no picture yet.
    assert_eq!(s.due(t0), Due::Now);
    s.take(&pic, &[], t0, seen()).unwrap();
    // A second with nothing changed: never due.
    for i in 1..=100u64 {
        assert_eq!(s.due(t0 + Duration::from_millis(i * 10)), Due::Idle);
    }
    // Damage elsewhere on the screen isn't the canvas's.
    s.damage(&[PxRect::new(400, 300, 50, 50)]);
    assert_eq!(s.due(t0 + Duration::from_secs(2)), Due::Idle);
    assert_eq!(s.copies(), 1);
    // Damage on it is.
    s.damage(&[PxRect::new(300, 200, 50, 50)]);
    assert_eq!(s.due(t0 + Duration::from_secs(2)), Due::Now);
}

#[test]
fn a_canvas_that_moves_or_another_mask_starts_afresh() {
    let mut all = Canvases::default();
    let c = CanvasConfig::default();
    let pic = screen(640, 480, BLUE);
    let a = PxRect::new(0, 0, 128, 128);
    let apps = vec!["org.example.Paint".to_string()];
    all.session(7, a, c, &apps)
        .take(&pic, &[], Instant::now(), seen());
    assert_eq!(all.session(7, a, c, &apps).due(Instant::now()), Due::Idle);
    assert!(
        all.session(7, PxRect::new(1, 0, 128, 128), c, &apps)
            .kept()
            .is_none()
    );
    all.session(7, a, c, &apps)
        .take(&pic, &[], Instant::now(), seen());
    assert!(all.session(7, a, c, &[]).kept().is_none(), "another mask");
    all.session(7, a, c, &apps)
        .take(&pic, &[], Instant::now(), seen());
    all.clear();
    assert!(all.get(7).is_none());
}

#[test]
fn crop_is_at_most_720_wide() {
    let mut pic = screen(1440, 600, BLUE);
    paint(&mut pic, PxRect::new(0, 0, 720, 600), RED);
    let small = tiles::downscale(&pic, 720);
    assert_eq!((small.width, small.height), (720, 300));
    assert_eq!(px(&small, 10, 10), RED);
    assert_eq!(px(&small, 700, 10), BLUE);
    // Never made larger.
    let narrow = screen(300, 200, BLUE);
    assert_eq!(tiles::downscale(&narrow, 720), narrow);
    // A crop is the pixels of the rect alone.
    let cut = tiles::crop(&pic, &PxRect::new(700, 0, 40, 10)).unwrap();
    assert_eq!((cut.width, cut.height), (40, 10));
    assert_eq!(px(&cut, 0, 0), RED);
    assert_eq!(px(&cut, 39, 0), BLUE);
    assert!(tiles::crop(&pic, &PxRect::new(2000, 0, 10, 10)).is_none());
}

fn node(id: u64, role: Role, bounds: Option<RectI>) -> Node {
    Node {
        bounds,
        ..Node::new(id, role)
    }
}

fn rect(x: i32, y: i32, w: i32, h: i32) -> Option<RectI> {
    Some(RectI { x, y, w, h })
}

/// A desktop: window 2 (Paint) holds canvas 3 and a password box 4 inside
/// it; window 5 is hidden whole; window 6 holds canvas 7 under a secure
/// group 8.
fn desk() -> Mirror {
    let mut root = node(1, Role::Desktop, rect(0, 0, 1440, 900));
    root.children = vec![2, 5, 6];
    let mut paint = node(2, Role::Window, rect(0, 0, 800, 600));
    paint.key = Some("window.org.example.Paint".into());
    paint.children = vec![3];
    let mut canvas = node(3, Role::Canvas, rect(0, 40, 800, 560));
    canvas.children = vec![4];
    let password = node(4, Role::PasswordInput, rect(10, 50, 100, 20));
    let mut hidden = node(5, Role::Window, rect(900, 0, 300, 300));
    hidden.states.insert(States::HIDDEN);
    let mut other = node(6, Role::Window, rect(0, 600, 600, 300));
    other.children = vec![8];
    let mut secure = node(8, Role::Group, rect(0, 600, 600, 300));
    secure.states.insert(States::SECURE);
    secure.children = vec![7];
    let inner = node(7, Role::Canvas, rect(0, 620, 600, 280));
    Mirror::from_tree(
        0,
        1,
        vec![root, paint, canvas, password, hidden, other, secure, inner],
        None,
    )
}

#[test]
fn only_a_canvas_nothing_hides_is_copied() {
    let m = desk();
    assert_eq!(canvas_in(&m, 3), Some((rect(0, 40, 800, 560).unwrap(), 2)));
    assert_eq!(canvas_in(&m, 7), None, "under a secure node");
    assert_eq!(canvas_in(&m, 2), None, "a window is no canvas");
    assert_eq!(canvas_in(&m, 4), None);
    assert_eq!(canvas_in(&m, 99), None);
    let secure = secure_bounds(&m);
    for r in [
        rect(10, 50, 100, 20),
        rect(900, 0, 300, 300),
        rect(0, 600, 600, 300),
    ] {
        assert!(secure.contains(&r.unwrap()), "{r:?} in {secure:?}");
    }
    assert!(!secure.contains(&rect(0, 40, 800, 560).unwrap()));
}

#[test]
fn a_kept_picture_is_reused_only_under_the_same_black_out() {
    // Fix round 1, Important 1: the kept picture was blacked out by the
    // window list of its copy. Once focus moves to an app that isn't
    // allowed (the whole picture black, Task 24), or a window over the
    // canvas changes, it may not be sent again: a new copy is taken.
    let area = PxRect::new(0, 0, 128, 128);
    let mut s = CanvasSession::new(area, CanvasConfig::default(), vec![]);
    let t0 = Instant::now();
    s.take(&screen(640, 480, BLUE), &[], t0, seen()).unwrap();
    assert!(s.kept_for(&seen()).is_some());
    let focus_elsewhere = BlackOut {
        all_black: true,
        over: vec![],
    };
    assert!(s.kept_for(&focus_elsewhere).is_none());
    let covered = BlackOut {
        all_black: false,
        over: vec![Shown {
            rect: pikko_agent::computer::Rect {
                x: 10.0,
                y: 10.0,
                width: 50.0,
                height: 50.0,
            },
            stacking: 0,
            allowed: false,
        }],
    };
    assert!(s.kept_for(&covered).is_none());
    // A copy under the new black-out is kept under it.
    s.take(
        &screen(640, 480, BLACK),
        &[],
        t0 + Duration::from_secs(1),
        focus_elsewhere.clone(),
    )
    .unwrap();
    assert!(s.kept_for(&focus_elsewhere).is_some());
    assert!(s.kept_for(&seen()).is_none());
    assert_eq!(px(s.kept_for(&focus_elsewhere).unwrap(), 5, 5), BLACK);
}
