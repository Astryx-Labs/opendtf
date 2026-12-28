//! Remove background with several cleared areas: Shift-click adds, a plain
//! click replaces the selected area, each area keeps its own tolerance and
//! mode, pins move, every change is one undo step, and old one-color
//! projects load as one area that renders the same.

use image::{Rgba, RgbaImage};

use crate::edit::{BgArea, BgMode, Edits, RemoveBg};
use crate::{Item, State, Tool};

/// Two white squares (left exactly white, right a little gray) on a mid
/// gray page, with a black frame inside the right one.
fn squares() -> RgbaImage {
    RgbaImage::from_fn(80, 40, |x, y| {
        let inner = (5..35).contains(&y);
        if inner && (5..35).contains(&x) {
            Rgba([255, 255, 255, 255])
        } else if inner && (45..75).contains(&x) {
            if (50..70).contains(&x) && (10..30).contains(&y) {
                Rgba([10, 10, 10, 255])
            } else {
                Rgba([228, 228, 228, 255])
            }
        } else {
            Rgba([128, 128, 128, 255])
        }
    })
}

fn state() -> State {
    let mut s = State::default();
    s.items.push(Item::new("squares.png", squares(), 80.0));
    s.select(Some(0));
    s.set_tool(Tool::RemoveBg);
    s
}

fn areas(s: &State) -> Vec<BgArea> {
    s.items[0]
        .edits
        .remove_bg
        .map(|r| r.areas().to_vec())
        .unwrap_or_default()
}

/// Alpha of item 0 at pixel (x, y) of its full-resolution working image.
fn alpha(s: &mut State, x: u32, y: u32) -> u8 {
    crate::scenes::render_all_now(s);
    s.items[0].image.get_pixel(x, y).0[3]
}

/// In the left (white) square.
const LEFT: (f32, f32) = (0.25, 0.5);
/// In the right square's gray border.
const RIGHT: (f32, f32) = (0.6, 0.15);

#[test]
fn shift_click_adds_an_area_and_a_plain_click_replaces_the_selected_one() {
    let mut s = state();
    s.remove_bg_at(0, LEFT.0, LEFT.1, false, false);
    assert_eq!(areas(&s).len(), 1);
    assert_eq!(areas(&s)[0].color, [255, 255, 255]);
    // Shift-click: a second area, selected.
    s.remove_bg_at(0, RIGHT.0, RIGHT.1, false, true);
    let a = areas(&s);
    assert_eq!(a.len(), 2);
    assert_eq!(a[1].color, [228, 228, 228]);
    assert_eq!(a[1].seed, Some([RIGHT.0, RIGHT.1]));
    assert_eq!(s.bg_selected(), 1);
    // Both regions are cleared; the gray page and the black frame stay.
    assert_eq!(alpha(&mut s, 10, 10), 0);
    assert_eq!(alpha(&mut s, 46, 6), 0);
    assert_eq!(alpha(&mut s, 1, 1), 255);
    assert_eq!(alpha(&mut s, 60, 20), 255);
    // A plain click replaces the selected area (now area 1), not area 2.
    s.bg_select(0);
    s.remove_bg_at(0, 0.75, 0.5, false, false);
    let b = areas(&s);
    assert_eq!(b.len(), 2);
    assert_eq!(b[0].color, [10, 10, 10], "area 1 now clears the frame");
    assert_eq!(b[1], a[1], "area 2 untouched");
    assert_eq!(alpha(&mut s, 10, 10), 255, "the left square is back");
    assert_eq!(alpha(&mut s, 60, 20), 0);
    assert_eq!(alpha(&mut s, 46, 6), 0, "area 2 still clears the gray");
    // "Add area" armed: the next plain click adds.
    s.bg_toggle_adding();
    s.remove_bg_at(0, LEFT.0, LEFT.1, false, false);
    assert_eq!(areas(&s).len(), 3);
    assert!(!s.bg_adding, "add mode is one click");
    assert_eq!(s.bg_selected(), 2);
}

#[test]
fn each_area_has_its_own_tolerance_and_mode() {
    let mut s = state();
    s.remove_bg_at(0, LEFT.0, LEFT.1, false, false);
    s.remove_bg_at(0, RIGHT.0, RIGHT.1, false, true);
    s.bg_set_tolerance(0, 0.0, true);
    s.bg_set_tolerance(1, 3.0, true);
    s.bg_set_mode(0, BgMode::Global);
    let a = areas(&s);
    assert_eq!((a[0].tolerance, a[1].tolerance), (0.0, 3.0));
    assert_eq!((a[0].mode, a[1].mode), (BgMode::Global, BgMode::Flood));
    assert_eq!(alpha(&mut s, 10, 10), 0);
    assert_eq!(alpha(&mut s, 46, 6), 0);
    assert_eq!(alpha(&mut s, 1, 1), 255);
    // Area 2 Global at 45 % reaches the page: only area 2 changed.
    s.bg_set_mode(1, BgMode::Global);
    s.bg_set_tolerance(1, 45.0, true);
    let b = areas(&s);
    assert_eq!(b[0], a[0]);
    assert_eq!((b[1].mode, b[1].tolerance), (BgMode::Global, 45.0));
    assert_eq!(
        alpha(&mut s, 1, 1),
        0,
        "the page is within 45 % of the gray"
    );
    assert_eq!(alpha(&mut s, 60, 20), 255, "black is not");
}

#[test]
fn removing_and_moving_change_only_their_area() {
    let mut s = state();
    s.remove_bg_at(0, LEFT.0, LEFT.1, false, false);
    s.remove_bg_at(0, RIGHT.0, RIGHT.1, false, true);
    // A pin drag onto the black frame: the area takes the color there.
    for (u, v) in [(0.62, 0.3), (0.64, 0.4)] {
        s.bg_move_pin(0, 1, u, v, false);
    }
    s.bg_move_pin(0, 1, 0.75, 0.5, true);
    let a = areas(&s);
    assert_eq!(a[1].color, [10, 10, 10]);
    assert_eq!(a[1].seed, Some([0.75, 0.5]));
    assert_eq!(a[1].tolerance, 12.0, "a move keeps the tolerance");
    assert_eq!(a[0].color, [255, 255, 255]);
    assert_eq!(alpha(&mut s, 60, 20), 0, "the frame is cleared now");
    assert_eq!(alpha(&mut s, 46, 6), 255, "the gray is back");
    assert_eq!(alpha(&mut s, 10, 10), 0, "area 1 still clears the white");
    // Remove area 1: area 2 is the only one left (and stays selected).
    s.bg_remove(0);
    assert_eq!(areas(&s), vec![a[1]]);
    assert_eq!(s.bg_selected(), 0);
    assert_eq!(alpha(&mut s, 10, 10), 255);
    assert_eq!(alpha(&mut s, 60, 20), 0);
    // Removing the last area restores the background.
    s.bg_remove(0);
    assert!(s.items[0].edits.remove_bg.is_none());
    assert_eq!(alpha(&mut s, 60, 20), 255);
}

#[test]
fn add_tolerance_mode_move_and_remove_are_each_one_undo_step() {
    let mut s = state();
    let none = s.items[0].edits;
    s.remove_bg_at(0, LEFT.0, LEFT.1, false, false);
    let a = s.items[0].edits;
    s.remove_bg_at(0, RIGHT.0, RIGHT.1, false, true);
    let b = s.items[0].edits;
    // A tolerance drag: several steps, one undo step.
    for v in [13.0, 15.0, 18.0] {
        s.bg_set_tolerance(1, v, false);
    }
    s.bg_set_tolerance(1, 20.0, true);
    let c = s.items[0].edits;
    s.bg_set_mode(1, BgMode::Global);
    let d = s.items[0].edits;
    // A pin drag: one undo step.
    s.bg_move_pin(0, 1, 0.62, 0.3, false);
    s.bg_move_pin(0, 1, 0.75, 0.5, true);
    let e = s.items[0].edits;
    s.bg_remove(0);
    let f = s.items[0].edits;
    assert_eq!(f.remove_bg.map(|r| r.len()), Some(1));
    for want in [e, d, c, b, a, none] {
        assert!(s.undo());
        assert_eq!(s.items[0].edits, want);
    }
    for want in [a, b, c, d, e, f] {
        assert!(s.redo());
        assert_eq!(s.items[0].edits, want);
    }
    // And the undone pixels follow.
    assert!(s.undo());
    assert!(s.undo());
    assert_eq!(s.items[0].edits, d);
    assert_eq!(alpha(&mut s, 46, 6), 0);
}

#[test]
fn selecting_an_area_is_no_undo_step() {
    let mut s = state();
    s.remove_bg_at(0, LEFT.0, LEFT.1, false, false);
    s.remove_bg_at(0, RIGHT.0, RIGHT.1, false, true);
    let n = s.undo.len();
    s.bg_select(0);
    assert_eq!(s.bg_selected(), 0);
    s.bg_toggle_adding();
    s.bg_toggle_adding();
    assert_eq!(s.undo.len(), n);
}

#[test]
fn remove_white_and_black_set_the_selected_area() {
    let mut s = state();
    // No area yet: one is added, as before areas (white from the edges).
    s.remove_color([255, 255, 255]);
    let a = areas(&s);
    assert_eq!(
        a,
        vec![BgArea {
            color: [255, 255, 255],
            seed: None,
            ..BgArea::default()
        }]
    );
    // With two areas, the selected one takes the color, from the edges,
    // keeping its tolerance; the other is untouched.
    s.remove_bg_at(0, RIGHT.0, RIGHT.1, false, true);
    s.bg_set_tolerance(1, 9.0, true);
    s.remove_color([0, 0, 0]);
    let b = areas(&s);
    assert_eq!(b.len(), 2);
    assert_eq!(b[0], a[0]);
    assert_eq!(
        (b[1].color, b[1].seed, b[1].tolerance),
        ([0, 0, 0], None, 9.0)
    );
    assert!(s.undo());
    assert_eq!(areas(&s)[1].color, [228, 228, 228]);
}

#[test]
fn the_wand_adds_with_shift_and_always_floods() {
    let mut s = state();
    s.set_tool(Tool::Wand);
    s.bg.mode = BgMode::Global;
    s.remove_bg_at(0, LEFT.0, LEFT.1, true, false);
    s.remove_bg_at(0, RIGHT.0, RIGHT.1, true, true);
    let a = areas(&s);
    assert_eq!(a.len(), 2);
    assert!(a.iter().all(|a| a.mode == BgMode::Flood));
    assert_eq!(alpha(&mut s, 10, 10), 0);
    assert_eq!(alpha(&mut s, 46, 6), 0);
    assert_eq!(alpha(&mut s, 1, 1), 255);
    // A plain wand click replaces the selected area (2).
    s.remove_bg_at(0, 0.75, 0.5, true, false);
    assert_eq!(areas(&s).len(), 2);
    assert_eq!(areas(&s)[1].color, [10, 10, 10]);
}

#[test]
fn the_header_chips_count_areas() {
    assert_eq!(crate::view_edit::areas_note(1), "on");
    assert_eq!(crate::view_edit::areas_note(3), "3 areas");
    // The tool bar's chip: one area counts as a change, as before.
    let mut s = state();
    assert_eq!(s.tool_changes(), None);
    s.remove_bg_at(0, LEFT.0, LEFT.1, false, false);
    assert_eq!(s.tool_changes().as_deref(), Some("1 change"));
    s.remove_bg_at(0, RIGHT.0, RIGHT.1, false, true);
    assert_eq!(s.tool_changes().as_deref(), Some("2 areas"));
    s.edit(|e| e.choke_px = 1);
    assert_eq!(s.tool_changes().as_deref(), Some("2 areas · 1 edge change"));
    s.edit(|e| e.solid_edges = Some(128));
    s.set_tool(Tool::Wand);
    assert_eq!(
        s.tool_changes().as_deref(),
        Some("2 areas · 2 edge changes")
    );
}

#[test]
fn areas_stop_at_the_cap() {
    let mut s = state();
    s.remove_bg_at(0, LEFT.0, LEFT.1, false, false);
    for _ in 1..crate::edit::MAX_BG_AREAS {
        s.remove_bg_at(0, RIGHT.0, RIGHT.1, false, true);
    }
    assert_eq!(areas(&s).len(), crate::edit::MAX_BG_AREAS);
    let before = s.items[0].edits;
    let n = s.undo.len();
    s.remove_bg_at(0, LEFT.0, LEFT.1, false, true);
    assert_eq!(s.items[0].edits, before);
    assert_eq!(s.undo.len(), n, "no undo step for a refused add");
}

/// Old projects (one color, one point) load as one area that renders byte
/// for byte as the same click does, and a one-area design saves in the old
/// format. (The pixel-level proof against the old algorithm is in
/// `opendtf_rip::bgmask`.)
#[test]
fn old_one_color_edits_load_as_one_area_and_render_the_same() {
    let old = r#"{"remove_bg":{"color":[228,228,228],"tolerance":4.0,"mode":"flood","seed":[0.6,0.15]},"choke_px":1}"#;
    let e: Edits = serde_json::from_str(old).unwrap();
    let r = e.remove_bg.unwrap();
    assert_eq!(r.len(), 1);
    assert_eq!(
        *r.first(),
        BgArea {
            color: [228, 228, 228],
            tolerance: 4.0,
            mode: BgMode::Flood,
            seed: Some([0.6, 0.15]),
        }
    );
    // Older files may leave fields out (serde defaults).
    let e2: Edits = serde_json::from_str(r#"{"remove_bg":{"mode":"global","seed":null}}"#).unwrap();
    assert_eq!(
        *e2.remove_bg.unwrap().first(),
        BgArea {
            mode: BgMode::Global,
            ..BgArea::default()
        }
    );
    let e3: Edits = serde_json::from_str(r#"{"remove_bg":{}}"#).unwrap();
    assert_eq!(e3.remove_bg, Some(RemoveBg::default()));
    // Saving one area writes the old flat fields only (older versions read it).
    let v: serde_json::Value = serde_json::to_value(e).unwrap();
    assert_eq!(v["remove_bg"], serde_json::to_value(r.first()).unwrap());
    let keys: Vec<&String> = v["remove_bg"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["color", "mode", "seed", "tolerance"]);
    let parsed: serde_json::Value = serde_json::from_str(old).unwrap();
    let again: Edits = serde_json::from_value(parsed).unwrap();
    assert_eq!(again, e);
    // The same edit made by clicking renders the same pixels.
    let mut s = state();
    s.remove_bg_at(0, RIGHT.0, RIGHT.1, false, false);
    s.bg_set_tolerance(0, 4.0, true);
    s.edit(|x| x.choke_px = 1);
    assert_eq!(s.items[0].edits, e);
    let made = crate::edit::apply(&s.items[0].source, &e);
    crate::scenes::render_all_now(&mut s);
    assert_eq!(made.as_raw(), s.items[0].image.as_raw());
}

#[test]
fn several_areas_round_trip_and_older_readers_see_the_first() {
    let mut r = RemoveBg::one(BgArea {
        color: [1, 2, 3],
        tolerance: 5.0,
        mode: BgMode::Global,
        seed: Some([0.1, 0.2]),
    });
    r.push(BgArea {
        seed: Some([0.7, 0.8]),
        ..BgArea::default()
    });
    let e = Edits {
        remove_bg: Some(r),
        ..Default::default()
    };
    let text = serde_json::to_string(&e).unwrap();
    let back: Edits = serde_json::from_str(&text).unwrap();
    assert_eq!(back, e);
    // The flat fields are the first area: a 1.3 reader keeps that one.
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["remove_bg"]["color"], serde_json::json!([1, 2, 3]));
    assert_eq!(v["remove_bg"]["areas"].as_array().map(|a| a.len()), Some(2));
}

/// A project saved with two areas opens with both.
#[test]
fn a_project_keeps_every_area() {
    let dir = std::env::temp_dir().join(format!(
        "opendtf-bg-areas-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let art = dir.join("squares.png");
    squares().save(&art).unwrap();
    let mut s = State::default();
    s.add(&[art]);
    s.select(Some(0));
    s.remove_bg_at(0, LEFT.0, LEFT.1, false, false);
    s.remove_bg_at(0, RIGHT.0, RIGHT.1, false, true);
    s.bg_set_tolerance(1, 7.0, true);
    let want = s.items[0].edits;
    assert_eq!(want.remove_bg.map(|r| r.len()), Some(2));
    let path = s.save_project_to(&dir.join("two.opendtf")).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    let f = crate::project::parse(&text).unwrap();
    let mut t = State::default();
    t.load_project(f, path.parent());
    assert_eq!(t.items[0].edits, want);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The sample photo (a corgi on a white sweep: `OPENDTF_SCENE_ART`
/// /background-removal/corgi.jpg; skipped without it): the backdrop as one
/// Connected area, the gray floor shadows by the paws as more low-tolerance
/// ones ([`crate::scenes::corgi_areas`]). The backdrop and the floor are
/// cleared; the white chest, the ruff and the face stay.
#[test]
fn corgi_areas_clear_the_backdrop_and_the_floor_but_keep_the_chest() {
    let Some(p) = crate::scenes::scene_art("background-removal")
        .into_iter()
        .find(|p| p.file_name().is_some_and(|n| n == "corgi.jpg"))
    else {
        eprintln!("skipped: OPENDTF_SCENE_ART/background-removal/corgi.jpg is not there");
        return;
    };
    let mut s = State::default();
    s.add(&[p]);
    crate::scenes::corgi_areas(&mut s);
    crate::scenes::render_all_now(&mut s);
    let r = s.items[0].edits.remove_bg.unwrap();
    assert_eq!(r.len(), 3);
    let cleared = |img: &RgbaImage, r: [f32; 4]| {
        let (w, h) = img.dimensions();
        let (x0, y0) = ((r[0] * w as f32) as u32, (r[1] * h as f32) as u32);
        let (x1, y1) = ((r[2] * w as f32) as u32, (r[3] * h as f32) as u32);
        let (mut n, mut c) = (0u64, 0u64);
        for y in y0..y1 {
            for x in x0..x1 {
                n += 1;
                c += (img.get_pixel(x, y).0[3] == 0) as u64;
            }
        }
        c as f32 / n as f32
    };
    // Regions (fractions of the photo), picked by inspecting it: the
    // backdrop above the ears, the floor strip at the bottom, the gray
    // shadow left of the front paws, the white chest, the face.
    const BACKDROP: [f32; 4] = [0.0, 0.0, 1.0, 0.25];
    const FLOOR: [f32; 4] = [0.0, 0.93, 1.0, 1.0];
    const SHADOW: [f32; 4] = [0.20, 0.84, 0.45, 0.88];
    const SHADOW_R: [f32; 4] = [0.76, 0.76, 0.86, 0.88];
    const CHEST: [f32; 4] = [0.52, 0.64, 0.66, 0.74];
    const RUFF: [f32; 4] = [0.67, 0.55, 0.71, 0.62];
    const FACE: [f32; 4] = [0.45, 0.45, 0.62, 0.55];
    let img = s.items[0].image.clone();
    let [backdrop, floor, shadow, shadow_r, chest, ruff, face] =
        [BACKDROP, FLOOR, SHADOW, SHADOW_R, CHEST, RUFF, FACE].map(|r| cleared(&img, r));
    // The backdrop area alone leaves most of the shadow.
    let mut one = (*s.items[0].source).clone();
    crate::edit::remove_bg(&mut one, &RemoveBg::one(*r.first()));
    let shadow_one = cleared(&one, SHADOW);
    eprintln!(
        "backdrop {backdrop:.3} floor {floor:.3} shadow {shadow:.3} (backdrop area alone {shadow_one:.3}) right shadow {shadow_r:.3} chest {chest:.3} ruff {ruff:.3} face {face:.3}"
    );
    assert!(backdrop > 0.95, "backdrop {backdrop}");
    assert!(floor > 0.95, "floor {floor}");
    assert!(shadow > 0.8, "shadow {shadow}");
    assert!(
        shadow > shadow_one + 0.3,
        "the floor area clears the shadow"
    );
    assert!(chest < 0.01, "chest {chest}");
    assert!(face < 0.01, "face {face}");
}

/// The sample photo (a dachshund on white: `OPENDTF_SCENE_ART`
/// /background-removal/dachshund.jpg; skipped without it) with the site's
/// areas ([`crate::scenes::DOG_AREAS`]): the backdrop and the floor between
/// the legs are cleared; the face, the collar's buckle and its cream lining
/// stay (above about 12 % the backdrop's flood runs into the lining).
#[test]
fn dachshund_areas_clear_the_floor_but_keep_the_collar_lining() {
    let Some(p) = crate::scenes::scene_art("background-removal")
        .into_iter()
        .find(|p| p.file_name().is_some_and(|n| n == "dachshund.jpg"))
    else {
        eprintln!("skipped: OPENDTF_SCENE_ART/background-removal/dachshund.jpg is not there");
        return;
    };
    let mut s = State::default();
    s.add(&[p]);
    crate::scenes::dog_areas(&mut s, &crate::scenes::DOG_AREAS, 2, true);
    crate::scenes::render_all_now(&mut s);
    assert_eq!(
        s.items[0].edits.remove_bg.as_ref().map(|r| r.len()),
        Some(3)
    );
    let img = s.items[0].image.clone();
    let cleared = |r: [f32; 4]| {
        let (w, h) = img.dimensions();
        let (x0, y0) = ((r[0] * w as f32) as u32, (r[1] * h as f32) as u32);
        let (x1, y1) = ((r[2] * w as f32) as u32, (r[3] * h as f32) as u32);
        let (mut n, mut c) = (0u64, 0u64);
        for y in y0..y1 {
            for x in x0..x1 {
                n += 1;
                c += (img.get_pixel(x, y).0[3] == 0) as u64;
            }
        }
        c as f32 / n as f32
    };
    // Fractions of the photo, picked on it.
    let backdrop = cleared([0.0, 0.0, 1.0, 0.08]);
    let between = cleared([0.40, 0.70, 0.50, 0.76]);
    let face = cleared([0.40, 0.25, 0.60, 0.35]);
    let buckle = cleared([0.43, 0.475, 0.52, 0.515]);
    let lining = cleared([0.365, 0.36, 0.39, 0.42]);
    eprintln!(
        "backdrop {backdrop:.3} between {between:.3} face {face:.3} buckle {buckle:.3} lining {lining:.3}"
    );
    assert!(backdrop > 0.95, "backdrop {backdrop}");
    assert!(between > 0.9, "floor between the legs {between}");
    assert!(face < 0.01, "face {face}");
    assert!(buckle < 0.01, "buckle {buckle}");
    assert!(lining < 0.05, "collar lining {lining}");
}

/// An anti-aliased red disc on light gray (a logo exported with its
/// background), 4×4 supersampled.
fn logo() -> RgbaImage {
    let (bg, fg) = ([225.0f32, 228.0, 232.0], [200.0f32, 30.0, 40.0]);
    RgbaImage::from_fn(120, 120, |x, y| {
        let mut c = 0.0;
        for sy in 0..4 {
            for sx in 0..4 {
                let (px, py) = (
                    x as f32 + (sx as f32 + 0.5) / 4.0,
                    y as f32 + (sy as f32 + 0.5) / 4.0,
                );
                if ((px - 60.0).powi(2) + (py - 60.0).powi(2)).sqrt() < 45.0 {
                    c += 1.0 / 16.0;
                }
            }
        }
        let m = |i: usize| (fg[i] * c + bg[i] * (1.0 - c)).round() as u8;
        Rgba([m(0), m(1), m(2), 255])
    })
}

/// 1.12.5 refines the cutout's edge: the ghost-pixel check still finds
/// none on the clean result (every pixel fully opaque or fully clear).
#[test]
fn a_refined_cutout_has_no_ghost_pixels() {
    let mut s = State::default();
    s.items.push(Item::new("logo.png", logo(), 40.0));
    s.select(Some(0));
    s.set_tool(Tool::RemoveBg);
    s.remove_bg_at(0, 0.02, 0.02, true, false);
    crate::scenes::render_all_now(&mut s);
    assert!(
        s.items[0].image.pixels().any(|p| p.0[3] == 0),
        "background cleared"
    );
    assert_eq!(s.items[0].semi_px, 0);
}

/// The preview is the print job at a lower dpi: it smooths outlines the
/// same way (a cutout's preview differs from 1.12.4's raster), so the
/// canvas shows what prints.
#[test]
fn the_preview_smooths_outlines_like_the_print() {
    let mut img = logo();
    for p in img.pixels_mut() {
        if p.0[0] > 210 {
            p.0[3] = 0;
        }
    }
    // 120 px over 80 mm: 38 px/in, smoothed when printed.
    let s = crate::render::Settings {
        width_mm: 80.0,
        ..Default::default()
    };
    let on = crate::render::render(&img, s.clone()).unwrap();
    let off = crate::render::render(
        &img,
        crate::render::Settings {
            smooth_edges: false,
            ..s
        },
    )
    .unwrap();
    assert_ne!(on.garment.data, off.garment.data);
}

mod add_more {
    use super::*;

    fn keys(s: State) -> (Vec<String>, State) {
        let mut rt = rune::Runtime::new(
            s,
            crate::view::view,
            (1400.0, 900.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(1.0 / 60.0);
        let k = rt
            .elements()
            .into_iter()
            .filter_map(|e| e.key.clone())
            .collect();
        (k, std::mem::take(&mut rt.state))
    }

    fn has(k: &[String], key: &str) -> bool {
        k.iter().any(|x| x == key)
    }

    fn one() -> State {
        let mut s = State::default();
        s.prefs.prefs.add_more_hint_done = false;
        s.items.push(Item::new("logo.png", logo(), 40.0));
        s
    }

    /// An empty sheet shows the drop zone and its button, and the list's +.
    #[test]
    fn an_empty_sheet_shows_the_drop_zone() {
        let (k, _) = keys(State::default());
        assert!(
            has(&k, "empty-drop") && has(&k, "empty-add") && has(&k, "layers-add"),
            "{k:?}"
        );
        assert!(!has(&k, "add-more-hint"));
        // The sheet itself is drawn too (the film with its guard strips).
        assert!(has(&k, "stage"), "{k:?}");
    }

    /// One design: the hint (and no drop zone); closing it is for good.
    #[test]
    fn one_design_shows_the_hint_until_it_is_closed() {
        let (k, mut s) = keys(one());
        assert!(has(&k, "add-more-hint") && !has(&k, "empty-drop"), "{k:?}");
        assert!(has(&k, "hint-add") && has(&k, "hint-copies") && has(&k, "hint-close"));
        s.add_more_hint_close();
        assert!(s.prefs.prefs.add_more_hint_done);
        let (k, _) = keys(s);
        assert!(!has(&k, "add-more-hint"));
    }

    /// Two or more designs: no hint, and it doesn't come back at one.
    #[test]
    fn two_designs_end_the_hint_for_good() {
        let mut s = one();
        assert!(s.add_more_hint());
        assert!(!s.tick_add_more_hint(), "one design: nothing to do");
        s.items.push(Item::new("logo2.png", logo(), 40.0));
        assert!(!s.add_more_hint());
        assert!(s.tick_add_more_hint());
        assert!(s.prefs.prefs.add_more_hint_done);
        s.items.truncate(1);
        assert!(!s.add_more_hint(), "never again");
        let (k, _) = keys(s);
        assert!(!has(&k, "add-more-hint"));
    }

    /// The hint's Add copies… opens Copies for the design; while the hint
    /// shows, the Copies field is outlined.
    #[test]
    fn the_hint_points_at_copies() {
        let mut s = one();
        s.collapsed = [false; 6];
        s.select(Some(0));
        let (k, mut s) = keys(s);
        assert!(has(&k, "copies-outline"), "{k:?}");
        s.select(None);
        s.add_more_hint_copies();
        assert!(s.gang.copies_open && s.is_selected(0));
    }

    /// Files dragged over the window light up the canvas with their count;
    /// leaving or dropping clears it.
    #[test]
    fn dragging_files_over_the_window_shows_the_drop_target() {
        let mut rt = rune::Runtime::new(
            one(),
            crate::view::view,
            (1400.0, 900.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(1.0 / 60.0);
        let files = vec![
            std::path::PathBuf::from("/tmp/a.png"),
            std::path::PathBuf::from("/tmp/b.png"),
            std::path::PathBuf::from("/tmp/c.png"),
        ];
        rt.drag_files(files, Some((700.0, 450.0)));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.drop_over, Some(3));
        assert!(
            rt.elements()
                .into_iter()
                .any(|e| e.key.as_deref() == Some("drop-over"))
        );
        rt.drag_files_leave();
        rt.frame(1.0);
        rt.frame(1.0);
        assert_eq!(rt.state.drop_over, None);
        assert!(
            !rt.elements()
                .into_iter()
                .any(|e| e.key.as_deref() == Some("drop-over"))
        );
    }
}
