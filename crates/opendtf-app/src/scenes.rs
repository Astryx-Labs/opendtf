//! Headless scenes (`--snap app.png --scene NAME`): each sets up a state,
//! renders previews synchronously and never touches the printer.

use std::path::Path;

use crate::edit::BgMode;
use crate::media::MediaKind;
use crate::{Help, Item, PrintFlow, State, Tool, device, print, render};
use image::RgbaImage;
use opendtf_protocol::weave::{PrintDirection, WeaveStep, WhiteVolume};

/// Your printer's profile package (never in the repo): the profile scenes
/// load it from `OPENDTF_PMM` and fall back to the built-in conversion.
fn scene_pmm() -> std::path::PathBuf {
    std::env::var_os("OPENDTF_PMM")
        .map(Into::into)
        .unwrap_or_default()
}

/// Headless scene: two artworks placed on the sheet, rendered synchronously.
/// The test sheet (for other modules' scenes).
pub fn scene_sheet_pub(s: &mut State) {
    scene_sheet(s);
}

/// Headless: the cap and wiper station stopped after a failed move: the
/// banner and its retry.
fn scene_station_stopped(s: &mut State) {
    scene_sheet(s);
    opendtf_usb::station::set_fault(
        "clean: tray up 1550 did not end as expected (400F=0x19 4A0C=0x00)",
    );
}

fn scene_sheet(s: &mut State) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-images");
    s.add(&[
        root.join("gradient-circle.png"),
        root.join("patches-kcmyrgw-1cm.png"),
    ]);
    s.items[0].w_mm = 120.0;
    s.items[1].w_mm = 150.0;
    s.auto_arrange();
    render_all_now(s);
    s.select(Some(0));
}

/// The canvas as the film: Ride Local (8.5 in) aligned left at the print
/// start, the shaded film guard on the left, the whole film fitted.
/// `short`: a 150 mm print start, so the carriage can't reach the film's far
/// edge (the Out of reach strip).
fn scene_film_edge(s: &mut State, short: bool) {
    s.set_printer_model(opendtf_protocol::model::PrinterModel::Pro);
    one_design_sheet(s, "ride-local", 8.5);
    if short {
        s.set_print(|p| p.margin_mm = 150.0);
    }
    s.select_all();
    s.align(crate::Align::Left);
    s.align(crate::Align::Top);
    s.select(None);
    s.zoom_fit();
}

/// Headless: render every item's preview synchronously.
pub fn render_all_now(s: &mut State) {
    for it in &mut s.items {
        it.process_now();
    }
    s.processing = false;
    s.proc_job.cancel();
    s.live_inflight = false;
    s.live_job.cancel();
    s.settle.cancel();
    s.queue.clear();
    s.inflight = false;
    for i in 0..s.items.len() {
        let st = s.settings_for(&s.items[i]);
        let img = s.items[i].image.clone();
        let r = render::render(&img, st);
        let w = s.items[i].w_mm;
        s.apply((i, w, img, r));
    }
    s.proofs_now();
}

fn scene_halftone(s: &mut State) {
    scene_sheet(s);
    s.tool = Tool::Halftone;
}

/// Headless: the circle halftoned with 20 LPI dots, synchronously.
fn scene_halftoned(s: &mut State) {
    scene_sheet(s);
    s.tool = Tool::Halftone;
    s.halftone.pattern = 0;
    s.halftone.lpi = 20.0;
    s.apply_halftone();
    render_all_now(s);
    s.zoom = 3.0;
}

/// Headless: the dark photo knocked out for a black shirt (shadows fade
/// out through dots) next to a halftoned circle, previewed on a black
/// garment, with the Halftone tool's panel open.
fn scene_knockout(s: &mut State) {
    scene_sheet(s);
    s.items[0].w_mm = 60.0;
    add_photo(s);
    let photo = s.items.len() - 1;
    s.items[photo].w_mm = 150.0;
    s.items[photo].x_mm = 70.0;
    s.select(Some(0));
    s.halftone.lpi = 25.0;
    s.set_halftone(true);
    s.select(Some(photo));
    s.set_knockout(Some(opendtf_rip::knockout::BLACK));
    s.set_garment(Some(crate::tools::GARMENTS[0].1));
    s.tool = Tool::Halftone;
    for it in &mut s.items {
        it.process_now();
    }
    render_all_now(s);
    s.zoom = 2.2;
}

/// Headless: a large solid design (a blue block with a red disc) with the
/// halftoned white underbase, shown in the White preview, zoomed in so the
/// dots and the solid rim at the edge show.
fn scene_white_halftone(s: &mut State) {
    let img = RgbaImage::from_fn(1000, 1000, |x, y| {
        let (dx, dy) = (x as f32 - 500.0, y as f32 - 500.0);
        if dx.hypot(dy) < 260.0 {
            image::Rgba([210, 40, 50, 255])
        } else if (60..940).contains(&x) && (60..940).contains(&y) {
            image::Rgba([30, 70, 170, 255])
        } else {
            image::Rgba([0, 0, 0, 0])
        }
    });
    let mut it = Item::new("solid block (procedural)", img, 100.0);
    it.x_mm = 5.0;
    it.y_mm = 5.0;
    s.items.push(it);
    s.select(Some(0));
    s.print.white_screen = Some(opendtf_rip::underbase::WhiteScreen::default());
    s.set_preview(2);
    s.collapsed[0] = true;
    s.collapsed[2] = false;
    s.preview_folded = true;
    render_all_now(s);
    s.zoom = 3.0;
}

/// A dark, colorful night scene (a lit bridge over water), made procedurally
/// so no photo has to live in the repo. Smooth gradients show grain; the
/// near-black sky and water show how much white lifts the shadows.
pub fn night_photo(w: u32, h: u32) -> RgbaImage {
    let (wf, hf) = (w as f32, h as f32);
    let horizon = 0.55 * hf;
    // Lights along the bridge deck: (x, color).
    let lamps: Vec<(f32, [f32; 3])> = (0..9)
        .map(|i| {
            let x = (0.08 + 0.105 * i as f32) * wf;
            let c = match i % 3 {
                0 => [255.0, 190.0, 90.0],
                1 => [255.0, 120.0, 60.0],
                _ => [120.0, 200.0, 255.0],
            };
            (x, c)
        })
        .collect();
    let deck = horizon - 0.06 * hf;
    RgbaImage::from_fn(w, h, |x, y| {
        let (xf, yf) = (x as f32, y as f32);
        let t = yf / horizon;
        // Sky: deep navy at the top to dusky purple/teal near the horizon.
        let mut c = if yf < horizon {
            [
                6.0 + 50.0 * t * t,
                8.0 + 22.0 * t + 30.0 * (xf / wf) * t,
                22.0 + 60.0 * t,
            ]
        } else {
            // Water: darker, with a little gradient.
            let u = (yf - horizon) / (hf - horizon);
            [
                4.0 + 10.0 * (1.0 - u),
                10.0 + 20.0 * (1.0 - u),
                18.0 + 30.0 * (1.0 - u),
            ]
        };
        // Bridge: deck and towers in near-black silhouette.
        let tower = [0.25, 0.75]
            .iter()
            .any(|&tx| (xf - tx * wf).abs() < 0.018 * wf && yf > 0.12 * hf && yf < horizon);
        let on_deck = (yf - deck).abs() < 0.012 * hf;
        // Suspension cables: parabolas between the towers.
        let cable = {
            let (a, b) = (0.25 * wf, 0.75 * wf);
            let mid = (a + b) / 2.0;
            let half = (b - a) / 2.0;
            let k = ((xf - mid) / half).clamp(-1.6, 1.6);
            let cy = 0.12 * hf + (deck - 0.12 * hf) * (1.0 - k * k).max(0.0);
            (yf - cy).abs() < 0.003 * hf && yf < deck
        };
        if tower || on_deck || cable {
            c = [10.0, 10.0, 14.0];
        }
        // Lamp glows (sky) and their streaky reflections (water).
        for (lx, lc) in &lamps {
            let dy = if yf < horizon {
                yf - (deck - 0.02 * hf)
            } else {
                // Stretch vertically on water: a streak.
                (yf - (2.0 * horizon - deck + 0.02 * hf)) * 0.15
            };
            let d2 = ((xf - lx) / (0.03 * wf)).powi(2) + (dy / (0.03 * hf)).powi(2);
            let g = (-d2).exp() * if yf < horizon { 1.0 } else { 0.55 };
            for i in 0..3 {
                c[i] += (lc[i] - c[i]).max(0.0) * g;
            }
        }
        // A faint moon.
        let md = ((xf - 0.85 * wf).powi(2) + (yf - 0.15 * hf).powi(2)).sqrt() / (0.035 * hf);
        let moon = (1.0 - md).clamp(0.0, 1.0).powf(0.3);
        for v in &mut c {
            *v += (230.0 - *v).max(0.0) * moon;
        }
        image::Rgba([c[0] as u8, c[1] as u8, c[2] as u8, 255])
    })
}

/// Real artwork for the screenshot scenes, when `OPENDTF_SCENE_ART` points at
/// a folder with one subfolder per shot (`workspace/`, `editing/`, `white/`,
/// `gang-sheet/`). The files stay outside the repository (photo licenses);
/// without the variable the scenes use the procedural test art.
pub fn scene_art(shot: &str) -> Vec<std::path::PathBuf> {
    let Some(root) = std::env::var_os("OPENDTF_SCENE_ART") else {
        return Vec::new();
    };
    let Ok(rd) = std::fs::read_dir(Path::new(&root).join(shot)) else {
        return Vec::new();
    };
    let mut v: Vec<_> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                matches!(
                    e.to_ascii_lowercase().as_str(),
                    "png" | "jpg" | "jpeg" | "webp" | "tif" | "tiff"
                )
            })
        })
        .collect();
    v.sort();
    v
}

/// One approved design from `OPENDTF_SCENE_ART/<shot>/<stem>.*`, if there.
pub fn scene_art_named(shot: &str, stem: &str) -> Option<std::path::PathBuf> {
    scene_art(shot)
        .into_iter()
        .find(|p| p.file_stem().and_then(|s| s.to_str()) == Some(stem))
}

/// A sheet with one design `w_in` wide at the top-left: the approved
/// `real-sheet/<stem>` when `OPENDTF_SCENE_ART` has it, else the test art.
fn one_design_sheet(s: &mut State, stem: &str, w_in: f32) {
    match scene_art_named("real-sheet", stem) {
        Some(p) => s.add(&[p]),
        None => {
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-images");
            s.add(&[root.join("gradient-circle.png")]);
        }
    }
    s.items.truncate(1);
    if let Some(it) = s.items.first_mut() {
        it.w_mm = w_in * 25.4;
        it.x_mm = 5.0;
        it.y_mm = 5.0;
    }
    render_all_now(s);
    s.select(None);
}

/// A small shop's batch of orders on one roll, from the real art in
/// `OPENDTF_SCENE_ART`: two full-front photos, a tiger cut-out, two text
/// designs and the pocket / sleeve cut-outs with copies. `nested`: shape-aware
/// auto-nest (else the plain shelf arrangement, "before Auto-nest"). False (and
/// nothing added) when the art isn't there.
pub fn order_sheet(s: &mut State, nested: bool) -> bool {
    let first = |shot: &str| scene_art(shot).into_iter().next();
    let (Some(front_a), Some(front_b), Some(tiger)) =
        (first("workspace"), first("editing"), first("white"))
    else {
        return false;
    };
    let cutouts = scene_art("gang-sheet");
    if cutouts.is_empty() {
        return false;
    }
    let inch = 25.4_f32;
    let add = |s: &mut State, p: &Path, w_in: f32, copies: u32| {
        let before = s.items.len();
        s.add(&[p.to_path_buf()]);
        if s.items.len() == before {
            return;
        }
        let i = s.items.len() - 1;
        s.items[i].w_mm = w_in * inch;
        if copies > 1 {
            s.select(Some(i));
            s.add_copies(copies - 1);
        }
    };
    add(s, &front_a, 10.5, 1);
    add(s, &front_b, 11.0, 1);
    add(s, &tiger, 6.0, 1);
    // Pocket (≈ 3–3.5 in) and sleeve (≈ 2.5–3 in) sizes, with copies.
    for p in &cutouts {
        let stem = p.file_stem().and_then(|x| x.to_str()).unwrap_or("");
        let (w, n) = match stem {
            "sunflower" => (3.5, 3),
            "monstera" => (3.0, 2),
            "butterfly" => (2.5, 2),
            "maple-leaf" => (2.5, 2),
            "chili" => (4.0, 1),
            _ => (3.0, 1),
        };
        add(s, p, w, n);
    }
    // Two invented text designs.
    for (text, font, color, w_in) in [
        ("SUNDAY MARKET", 2usize, [242u8, 183, 5], 9.0f32),
        ("CREW 2026", 3, [245, 245, 245], 6.0),
    ] {
        s.set_tool(Tool::Text);
        s.text.font = font;
        s.text.font_file = None;
        s.text.color = color;
        s.text.size_pt = 96.0;
        s.text_edit = rune::TextEdit::new(text);
        let before = s.items.len();
        s.add_text();
        if s.items.len() > before {
            let i = s.items.len() - 1;
            s.items[i].w_mm = w_in * inch;
        }
    }
    s.set_tool(Tool::Select);
    s.text_edit = rune::TextEdit::new("");
    render_all_now(s);
    // Lifted cut-outs have soft edges: Preflight's own fix, as a user would.
    s.make_edges_solid();
    render_all_now(s);
    s.auto_arrange();
    if nested {
        // Upright, as a shop keeps fronts and text (turning only saves a
        // little film on this order).
        s.gang.mode = crate::gang::Mode::Shapes;
        s.gang.turns = crate::gang::Turns::None;
        s.nest_now();
    }
    render_all_now(s);
    s.select(None);
    if std::env::var_os("OPENDTF_SCENE_DEBUG").is_some() {
        for (ok, m, _) in s.preflight_checks() {
            eprintln!("preflight {} {m}", if ok { "ok " } else { "BAD" });
        }
        eprintln!("items {} length {:.0} mm", s.items.len(), s.length_mm());
    }
    true
}

/// Select the order-sheet item whose name contains `part` (the first copy).
fn select_named(s: &mut State, part: &str) {
    if let Some(i) = s.items.iter().position(|it| it.name.contains(part)) {
        s.select(Some(i));
    }
}

/// The first real photo for `shot`, placed at `w_mm` wide; true if one was added.
fn add_scene_art(s: &mut State, shot: &str, w_mm: f32) -> bool {
    add_scene_art_file(s, shot, None, w_mm)
}

/// [`add_scene_art`], with `file` picked by name when given.
fn add_scene_art_file(s: &mut State, shot: &str, file: Option<&str>, w_mm: f32) -> bool {
    let Some(p) = scene_art(shot)
        .into_iter()
        .find(|p| file.is_none_or(|f| p.file_name().is_some_and(|n| n == f)))
    else {
        return false;
    };
    let before = s.items.len();
    s.add(&[p]);
    if s.items.len() == before {
        return false;
    }
    let it = s.items.last_mut().expect("added");
    it.w_mm = w_mm;
    it.x_mm = 5.0;
    it.y_mm = 5.0;
    s.select(Some(s.items.len() - 1));
    true
}

/// Load the procedural night photo (or the real one for `shot`) as the only
/// item on the sheet.
pub fn add_photo_for(s: &mut State, shot: &str) {
    if add_scene_art(s, shot, 240.0) {
        return;
    }
    add_photo(s);
}

/// Load the procedural night photo as the only item on the sheet.
pub fn add_photo(s: &mut State) {
    let mut it = Item::new("night-bridge (procedural)", night_photo(1200, 800), 240.0);
    it.x_mm = 5.0;
    it.y_mm = 5.0;
    s.items.push(it);
    s.select(Some(s.items.len() - 1));
}

/// Headless: dark photo with the default (photo) settings. Ink volume and
/// White are expanded so their photo controls show.
fn scene_photo(s: &mut State) {
    if order_sheet(s, true) {
        s.view_size = [880.0, 640.0];
        s.zoom_fit();
        s.set_preview(1);
        return;
    }
    s.collapsed[1] = false;
    s.collapsed[2] = false;
    add_photo_for(s, "workspace");
    render_all_now(s);
    s.set_preview(1);
}

/// Review scenes (the real order sheet): one design of the order selected
/// and framed, with a halftone / knockout / halftoned white applied.
fn review_on(s: &mut State, shot: &str, garment: Option<[u8; 3]>) -> bool {
    if !order_sheet(s, true) {
        return false;
    }
    s.view_size = [880.0, 640.0];
    s.set_garment(garment);
    if let Some(stem) = scene_art(shot)
        .first()
        .and_then(|p| p.file_stem())
        .and_then(|x| x.to_str())
        .map(str::to_string)
    {
        select_named(s, &stem);
        frame_selection(s);
    }
    true
}

/// The tiger as a dot screen on a black shirt: dots from the light areas,
/// knocked out (the shirt fills the shadows).
fn scene_review_halftone_dots(s: &mut State) {
    if !review_on(s, "white", Some([0x14, 0x14, 0x16])) {
        return;
    }
    s.set_tool(Tool::Halftone);
    s.set_halftone(true);
    s.halftone_live(true, |h| {
        h.pattern = 0;
        h.lpi = 30.0;
        h.angle = 22.0;
        h.knockout = true;
        h.from_light = true;
    });
    // Close enough to see the screen itself.
    s.zoom_fit_selection();
    render_all_now(s);
}

/// The macaw as a line screen on a white shirt.
fn scene_review_halftone_lines(s: &mut State) {
    if !review_on(s, "workspace", Some([0xf4, 0xf4, 0xf2])) {
        return;
    }
    s.set_tool(Tool::Halftone);
    s.set_halftone(true);
    s.halftone_live(true, |h| {
        h.pattern = 1;
        h.lpi = 25.0;
        h.angle = 45.0;
        h.knockout = true;
        h.from_light = false;
    });
    // Close enough to see the screen itself.
    s.zoom_fit_selection();
    render_all_now(s);
}

/// The tiger with a black-shirt knockout, previewed on a black shirt.
fn scene_review_knockout_black(s: &mut State) {
    if !review_on(s, "white", Some([0x14, 0x14, 0x16])) {
        return;
    }
    s.set_tool(Tool::Halftone);
    let dpi = s.item().map(|it| it.edit_dpi()).unwrap_or(300.0);
    s.edit_selected(|e| {
        e.knockout = Some(opendtf_rip::knockout::Knockout::for_garment([0, 0, 0], dpi));
    });
    render_all_now(s);
}

/// The Halftone & knockout panel: the tiger of the order sheet with the
/// Halftone tool (the procedural sheet without the scene art), the Preview
/// panel folded so the whole panel shows.
fn knockout_on(s: &mut State, garment: Option<[u8; 3]>) {
    if !review_on(s, "white", garment) {
        scene_sheet(s);
        s.set_garment(garment);
    }
    s.set_tool(Tool::Halftone);
    s.preview_folded = true;
    s.prefs.prefs.recent_shirts = vec![
        [0x7a, 0x1f, 0x2b],
        [0x1d, 0x2b, 0x4a],
        [0x8a, 0x8f, 0x96],
        [0x2f, 0x5d, 0x3a],
    ];
}

/// The panel with nothing selected.
fn scene_knockout_empty(s: &mut State) {
    knockout_on(s, None);
    s.select(None);
    render_all_now(s);
}

/// The tiger selected, a black shirt picked, still Solid.
fn scene_knockout_shirt(s: &mut State) {
    knockout_on(s, None);
    s.set_shirt(Some(opendtf_rip::knockout::BLACK));
    render_all_now(s);
}

/// The shirt picker open from the rainbow button, its eyedropper armed, a
/// slate shirt picked before.
fn scene_knockout_color_picking(s: &mut State) {
    knockout_on(s, None);
    s.set_shirt(Some([0x2e, 0x4a, 0x6b]));
    s.set_look(crate::look::Look::Knockout);
    s.toggle_picker(crate::colorpick::ColorTarget::Knockout);
    s.toggle_picker_dropper();
    render_all_now(s);
}

/// Knockout: the tiger on a navy shirt, the pink highlight on the sheet,
/// previewed on the shirt.
fn scene_knockout_tune(s: &mut State) {
    const NAVY: [u8; 3] = [0x1f, 0x2a, 0x44];
    knockout_on(s, Some(NAVY));
    s.set_shirt(Some(NAVY));
    s.set_look(crate::look::Look::Knockout);
    render_all_now(s);
}

/// Knockout on a black shirt with the highlight off: the finished look (a
/// cleaner hero shot than the navy one).
fn scene_knockout_tune_black(s: &mut State) {
    const BLACK: [u8; 3] = [0, 0, 0];
    knockout_on(s, Some(BLACK));
    s.set_shirt(Some(BLACK));
    s.set_look(crate::look::Look::Knockout);
    s.ko.no_highlight = true;
    render_all_now(s);
}

/// Both on a black shirt: the shirt drops out and the rest prints as
/// elliptical dots, the screen finer than the tested 45 lpi (the warning).
fn scene_halftone_both_dark(s: &mut State) {
    const BLACK: [u8; 3] = [0, 0, 0];
    knockout_on(s, Some(BLACK));
    s.set_shirt(Some(BLACK));
    s.prefs.prefs.lpi_held = Some(45.0);
    s.halftone_live(true, |h| {
        h.pattern = 1;
        h.lpi = 55.0;
        h.angle = 22.5;
    });
    s.set_look(crate::look::Look::Both);
    s.ko.no_highlight = true;
    render_all_now(s);
}

/// Halftone on a white shirt with the Fade curve open (Soft fade).
fn scene_halftone_white_curve(s: &mut State) {
    const WHITE: [u8; 3] = [255, 255, 255];
    knockout_on(s, Some(WHITE));
    s.set_shirt(Some(WHITE));
    s.halftone_live(true, |h| {
        h.pattern = 2;
        h.lpi = 30.0;
        h.angle = 45.0;
    });
    s.set_look(crate::look::Look::Halftone);
    s.set_curve_preset(0);
    s.ko.curve_open = true;
    render_all_now(s);
}

/// The same in the light theme.
fn scene_halftone_white_curve_light(s: &mut State) {
    scene_halftone_white_curve(s);
    light(s);
}

/// Printer › Print LPI test sheet…: round dots, black on a white
/// underbase, 45 lpi noted as the finest that held.
fn scene_lpi_test(s: &mut State) {
    knockout_on(s, Some([0, 0, 0]));
    s.prefs.prefs.lpi_held = Some(45.0);
    render_all_now(s);
    s.open_lpi_test();
}

/// The same in the light theme.
fn scene_lpi_test_light(s: &mut State) {
    scene_lpi_test(s);
    light(s);
}

/// The same in the light theme.
fn scene_knockout_tune_light(s: &mut State) {
    scene_knockout_tune(s);
    light(s);
}

/// Halftoned white underbase: the Print view's white channel of the order,
/// the macaw framed.
fn scene_review_white_screen(s: &mut State) {
    if !review_on(s, "workspace", None) {
        return;
    }
    s.print.white_screen = Some(opendtf_rip::underbase::WhiteScreen::default());
    s.collapsed = [true, true, false, true, true, true];
    s.set_preview(1);
    s.layer = 1;
    render_all_now(s);
}

/// Headless: the whole order on a black shirt (Image view, "On garment").
fn scene_garment_order(s: &mut State) {
    if order_sheet(s, true) {
        s.view_size = [880.0, 640.0];
        s.zoom_fit();
    } else {
        scene_sheet(s);
    }
    // Navy reads clearly against the dark film in a screenshot.
    s.set_garment(Some([0x1f, 0x2a, 0x44]));
    s.set_preview(0);
    if let Some(stem) = scene_art("white")
        .first()
        .and_then(|p| p.file_stem())
        .and_then(|x| x.to_str())
        .map(str::to_string)
    {
        select_named(s, &stem);
        frame_selection(s);
        s.select(None);
    }
    render_all_now(s);
}

/// Headless: the same photo with the earlier settings (small drops only, 60 % cap).
fn scene_photo_old(s: &mut State) {
    s.print.large_drops = false;
    s.print.dot_max = 0.6;
    scene_photo(s);
}

/// Headless: the photo in the Original view.
fn scene_photo_original(s: &mut State) {
    scene_photo(s);
    s.original_view = true;
}

/// Headless: dark-shirt mode on (full reduction, 10 % knockout).
fn scene_photo_dark(s: &mut State) {
    s.print.dark_reduce = 1.0;
    scene_photo(s);
}

/// Headless: dark-shirt mode, White layer.
fn scene_photo_dark_white(s: &mut State) {
    scene_photo_dark(s);
    s.set_preview(2);
}

/// Two small artworks near the carriage's home edge, so the sheet fits the
/// carriage range that prints today.
fn scene_small_sheet(s: &mut State) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-images");
    s.add(&[
        root.join("gradient-circle.png"),
        root.join("patches-kcmyrgw-1cm.png"),
    ]);
    let home_right = print::home_side() == "right";
    let roll = s.roll_mm;
    let (w0, w1) = (30.0, 32.0);
    s.items[0].w_mm = w0;
    s.items[1].w_mm = w1;
    s.items[0].y_mm = 5.0;
    s.items[1].y_mm = 5.0;
    if home_right {
        s.items[0].x_mm = roll - 5.0 - w0;
        s.items[1].x_mm = roll - 10.0 - w0 - w1;
    } else {
        s.items[0].x_mm = 5.0;
        s.items[1].x_mm = 10.0 + w0;
    }
    render_all_now(s);
    s.select(None);
}

/// Headless: "Print sheet" pressed; the plan prepared synchronously.
fn scene_print_confirm(s: &mut State) {
    scene_small_sheet(s);
    s.print_flow = match print::prepare(
        &s.sheet_items(),
        s.roll_mm,
        s.print.mirror,
        s.print.margin_mm,
        s.print.weave(),
    ) {
        Ok(mut p) => {
            p.set_auto_cut(s.print.auto_cut);
            PrintFlow::Confirm(Box::new(p))
        }
        Err(e) => PrintFlow::Refused(e),
    };
}

/// An Epson added as a system printer, mirrored for sublimation (a made-up list:
/// scenes never ask the computer).
fn seed_epson(s: &mut State) {
    s.sys.fake = Some(crate::sysprint::fake_printers());
    s.prefs.prefs.sys_printers = vec![crate::sysprint::SysPrinter {
        description: "EPSON ET-2800 Series".into(),
        mirror: true,
        ..crate::sysprint::SysPrinter::new("EPSON_ET_2800_Series")
    }];
}

/// Headless: the print dialog with the Epson chosen: paper, the mirrored
/// page preview, the summary.
fn scene_print_system_epson(s: &mut State) {
    seed_epson(s);
    // A paper proof: Mirror off (the default), Ride Local readable.
    s.prefs.prefs.sys_printers[0].mirror = false;
    one_design_sheet(s, "ride-local", 7.0);
    s.sheet_printer = Some("EPSON_ET_2800_Series".into());
    s.refresh_roll();
    s.request_print();
}

/// Headless: the print dialog with the Epson set to Split pages and a
/// sheet wider than Letter: two pages in the preview.
fn scene_print_system_split(s: &mut State) {
    seed_epson(s);
    s.prefs.prefs.sys_printers[0].tile = true;
    // 10.5 in wide: two Letter pages side by side, mirrored.
    one_design_sheet(s, "made-of-sunshine", 10.5);
    s.sheet_printer = Some("EPSON_ET_2800_Series".into());
    s.refresh_roll();
    s.request_print();
}

/// Headless: the print dialog with the M1630 chosen and an Epson added:
/// today's dialog with the Printer row on top.
fn scene_print_system_m1630(s: &mut State) {
    seed_epson(s);
    scene_print_confirm(s);
}

/// Headless: Settings › Printers with the Epson (ready) and the Canon (no
/// paper) added.
fn scene_prefs_system_printer(s: &mut State) {
    seed_epson(s);
    s.prefs
        .prefs
        .sys_printers
        .push(crate::sysprint::SysPrinter {
            description: "Canon G3070 series".into(),
            mirror: false,
            ..crate::sysprint::SysPrinter::new("Canon_G3070_series")
        });
    scene_prefs(s);
    s.prefs.page = crate::prefs::Page::Printers;
}

/// Board 41: an ET-2803 on OpenDTF's own driver (Wi-Fi), its made-up
/// network and USB, and a Canon on the computer's own driver.
fn seed_escp(s: &mut State) {
    use crate::escp_ui::{EscpPrinter, EscpState, EscpStatus, WifiConn};
    seed_epson(s);
    s.prefs.prefs.sys_printers[0] = crate::sysprint::SysPrinter {
        description: "Canon G3070 series".into(),
        mirror: false,
        ..crate::sysprint::SysPrinter::new("Canon_G3070_series")
    };
    s.prefs.prefs.escp_printers = vec![EscpPrinter {
        id: "epson-et2800-1".into(),
        profile: "epson-et2800".into(),
        name: "EPSON ET-2800 Series".into(),
        wifi: Some(WifiConn {
            ip: "192.168.1.72".into(),
            found_as: "EPSON ET-2800 Series".into(),
            typed: false,
        }),
        usb: false,
        use_usb: false,
        mirror: false,
        paper: String::new(),
        ink: String::new(),
    }];
    s.escp.fake_status = Some(std::collections::HashMap::from([(
        "epson-et2800-1".to_string(),
        EscpStatus {
            state: EscpState::Ready,
            inks: [('C', 62), ('M', 48), ('Y', 71), ('K', 84)]
                .into_iter()
                .map(|(color, pct)| crate::escp_ui::Ink {
                    color,
                    pct,
                    low: false,
                })
                .collect(),
        },
    )]));
    let f = |name: &str, ip: [u8; 4]| opendtf_protocol::netfind::Found {
        name: name.into(),
        model: name.into(),
        addr: std::net::Ipv4Addr::from(ip),
        services: vec!["_pdl-datastream._tcp".into()],
        raw_port: Some(9100),
    };
    s.escp.fake_found = Some(vec![
        f("EPSON ET-2800 Series", [192, 168, 1, 72]),
        f("EPSON ET-8550 Series", [192, 168, 1, 80]),
        f("HP OfficeJet Pro 9015e", [192, 168, 1, 41]),
    ]);
    s.escp.fake_usb = Some(Vec::new());
}

/// Board 42: the toolbar's printer picker with the M1630 chosen (moves
/// beside it) and the Epson and a Canon added.
fn scene_toolbar_m1630(s: &mut State) {
    seed_escp(s);
    one_design_sheet(s, "ride-local", 7.0);
}

/// The picker with the Epson chosen: name · state · ink, no moves.
fn scene_toolbar_epson(s: &mut State) {
    scene_toolbar_m1630(s);
    s.choose_printer(Some("escp:epson-et2800-1".into()));
}

/// The picker's ▾ menu with the Epson chosen.
fn scene_toolbar_epson_menu(s: &mut State) {
    scene_toolbar_epson(s);
    s.jog_open = true;
}

/// The picker's ▾ menu with the M1630 chosen (today's printer menu under
/// the printer list).
fn scene_toolbar_m1630_menu(s: &mut State) {
    scene_toolbar_m1630(s);
    s.jog_open = true;
}

/// The Epson out of paper (amber).
fn scene_toolbar_epson_no_paper(s: &mut State) {
    scene_toolbar_epson(s);
    if let Some(f) = s.escp.fake_status.as_mut()
        && let Some(st) = f.get_mut("epson-et2800-1")
    {
        st.state = crate::escp_ui::EscpState::OutOfPaper;
    }
}

/// The Epson printing, 34 % sent: progress in the picker, Stop beside it,
/// Print sheet reads Add to queue.
fn scene_toolbar_epson_printing(s: &mut State) {
    scene_toolbar_epson(s);
    let ctl = std::sync::Arc::new(opendtf_usb::escp::SendControl::default());
    ctl.sent.store(34, std::sync::atomic::Ordering::SeqCst);
    s.escp.active = Some(crate::escp_ui::EscpSending {
        id: "epson-et2800-1".into(),
        ctl,
        total: 100,
        queued: false,
    });
    s.escp.sending = true;
}

/// A computer printer chosen (the Canon): its state, no ink.
fn scene_toolbar_canon(s: &mut State) {
    scene_toolbar_m1630(s);
    s.choose_printer(Some("Canon_G3070_series".into()));
}

/// Print sheet ▾ with the Epson chosen and "Print on another printer ›"
/// open.
fn scene_toolbar_print_menu(s: &mut State) {
    scene_toolbar_epson(s);
    s.jobs.ui.add_menu = true;
    s.jobs.ui.other_open = true;
}

/// Headless: Settings › Printers with the OpenDTF driver group.
fn scene_prefs_escp(s: &mut State) {
    seed_escp(s);
    scene_prefs(s);
    s.prefs.page = crate::prefs::Page::Printers;
}

/// Headless: Add a printer… with the ET-2800 Series picked (before it's
/// added: an empty OpenDTF driver group).
fn scene_prefs_escp_add(s: &mut State) {
    seed_escp(s);
    s.prefs.prefs.escp_printers.clear();
    scene_prefs(s);
    s.prefs.page = crate::prefs::Page::Printers;
    s.open_add_printer();
    s.escp_pick(crate::escp_ui::Pick::Found(0));
}

/// Headless: Details… on the ET-2800 Series (Wi-Fi).
fn scene_prefs_escp_details(s: &mut State) {
    scene_prefs_escp(s);
    s.open_escp_details("epson-et2800-1");
}

/// The Epson's Details… on Page & color with Mirror on (sublimation).
fn scene_details_epson_mirror(s: &mut State) {
    scene_prefs_escp_details(s);
    if let Some(p) = s.prefs.prefs.escp_printers.first_mut() {
        p.mirror = true;
    }
}

/// Board 43: the Epson's Details… on General.
fn scene_details_epson_general(s: &mut State) {
    scene_prefs_escp_details(s);
    s.set_details_tab(crate::view_details::Kind::Epson, 0);
}

/// Board 43: the Epson's Details… on Maintenance.
fn scene_details_epson_maintenance(s: &mut State) {
    scene_prefs_escp_details(s);
    s.set_details_tab(crate::view_details::Kind::Epson, 2);
}

/// Board 43: the Epson out of paper (the header's state and warning line).
fn scene_details_epson_no_paper(s: &mut State) {
    scene_prefs_escp_details(s);
    if let Some(f) = s.escp.fake_status.as_mut()
        && let Some(st) = f.get_mut("epson-et2800-1")
    {
        st.state = crate::escp_ui::EscpState::OutOfPaper;
    }
}

/// Board 43: the M1630's Details… (General; Maintenance).
fn scene_details_m1630(s: &mut State) {
    seed_escp(s);
    scene_prefs(s);
    s.prefs.page = crate::prefs::Page::Printers;
    s.m1630_details = true;
}

fn scene_details_m1630_maintenance(s: &mut State) {
    scene_details_m1630(s);
    s.set_details_tab(crate::view_details::Kind::M1630, 9);
}

/// Board 43: a computer printer's Details… (Page & color; Printer driver).
fn scene_details_computer(s: &mut State) {
    scene_prefs_system_printer(s);
    s.prefs.sys_edit = Some(1);
}

fn scene_details_computer_driver(s: &mut State) {
    scene_details_computer(s);
    s.set_details_tab(crate::view_details::Kind::Computer, 1);
}

/// Headless: the print dialog with the ET-2800 Series picked.
fn scene_print_escp(s: &mut State) {
    seed_escp(s);
    one_design_sheet(s, "ride-local", 7.0);
    s.sheet_printer = Some("escp:epson-et2800-1".into());
    s.request_print();
}

/// Headless: Settings › M1630 with Change… open: both profiles, the
/// M1630 Pro chosen.
fn scene_prefs_profile_change(s: &mut State) {
    scene_prefs(s);
    s.prefs.page = crate::prefs::Page::Connection;
    s.prefs.profile_change_open = true;
}

/// Headless: Settings › Printers with one system printer (the Epson).
fn scene_prefs_system_printer_one(s: &mut State) {
    seed_epson(s);
    scene_prefs(s);
    s.prefs.page = crate::prefs::Page::Printers;
}

/// Headless: Settings › M1630 with the profile's Details… open.
fn scene_prefs_profile_details(s: &mut State) {
    scene_prefs(s);
    s.prefs.page = crate::prefs::Page::Connection;
    s.prefs.profile_details = true;
}

/// Headless: Settings › Printers, the Epson's Details… sheet.
fn scene_prefs_system_printer_edit(s: &mut State) {
    scene_prefs_system_printer(s);
    s.prefs.sys_edit = Some(0);
}

/// Headless: the Epson's Details… sheet with its driver's settings read
/// (made up from the ET-2800's Epson driver: paper type, quality, color
/// adjustment, Show all…).
fn scene_prefs_system_printer_driver(s: &mut State) {
    scene_prefs_system_printer(s);
    s.sys.drivers.insert(
        "EPSON_ET_2800_Series".into(),
        Ok(crate::sysprint::fake_epson_driver()),
    );
    s.prefs.sys_edit = Some(0);
    s.set_details_tab(crate::view_details::Kind::Computer, 1);
}

/// Headless: the Epson's Show all… list.
fn scene_prefs_system_printer_driver_all(s: &mut State) {
    scene_prefs_system_printer_driver(s);
    s.sys.driver_all = true;
}

/// Headless: the Details… sheet as Windows shows it (paper type and
/// quality from the DEVMODE, the driver's own window).
fn scene_prefs_system_printer_driver_windows(s: &mut State) {
    scene_prefs_system_printer(s);
    s.sys.drivers.insert(
        "EPSON_ET_2800_Series".into(),
        Ok(crate::sysprint::fake_windows_driver()),
    );
    s.prefs.sys_edit = Some(0);
    s.set_details_tab(crate::view_details::Kind::Computer, 1);
}

/// Headless: Settings › Printers with none added.
fn scene_prefs_printers_empty(s: &mut State) {
    s.sys.fake = Some(crate::sysprint::fake_printers());
    scene_prefs(s);
    s.prefs.page = crate::prefs::Page::Printers;
}

/// Headless: "Print sheet" with feather Fine, unidirectional, and the
/// automatic cutter on: passes, time and film in the plan.
fn scene_print_confirm_fine(s: &mut State) {
    s.print.feather = WeaveStep::Fine;
    s.print.direction = PrintDirection::Unidirectional;
    s.print.auto_cut = true;
    scene_print_confirm(s);
}

/// Headless: the Output section with Feather Fine, Unidirectional and the
/// automatic cutter on.
fn scene_output_feather_dir_cutter(s: &mut State) {
    scene_small_sheet(s);
    s.print.feather = WeaveStep::Fine;
    s.print.direction = PrintDirection::Unidirectional;
    s.print.auto_cut = true;
    s.select(Some(0));
    // Only Output open, so the new controls are on screen.
    s.collapsed = [true, true, true, true, false, true];
}

/// Headless: "Cut film now" chosen in the maintenance panel.
fn scene_cut_confirm(s: &mut State) {
    scene_small_sheet(s);
    s.usb = Some("M1630 Pro".into());
    s.link = device::Link::Ready;
    s.request_maint(print::MaintOp::Cut);
}

/// Headless: "Print sheet" with White ink volume set to Double.
fn scene_print_confirm_double(s: &mut State) {
    s.print.white_volume = WhiteVolume::Double;
    scene_print_confirm(s);
}

/// Headless: the White section with White ink volume set to Double.
fn scene_white_double(s: &mut State) {
    scene_small_sheet(s);
    s.print.white_volume = WhiteVolume::Double;
    s.select(Some(0));
    // Only White open, so the new control is on screen.
    s.collapsed = [true, true, false, true, true, true];
}

/// Headless: the White section's mode list, with Gradient (negative) and a
/// Frame the selected design with its neighbors: the full roll width and a
/// band of the sheet around it (screenshot scenes).
fn frame_selection(s: &mut State) {
    let Some(i) = s.primary() else { return };
    let it = &s.items[i];
    let band = (it.h_mm() + 180.0).max(260.0);
    let mid = it.y_mm + it.h_mm() / 2.0;
    let len = s.length_mm();
    let y0 = (mid - band / 2.0).clamp(0.0, (len - band).max(0.0));
    let r = [0.0, y0, s.roll_mm, band.min(len)];
    s.zoom_to_area(r);
}

/// 4 px spread, so the conditional controls show.
fn scene_white_modes(s: &mut State) {
    s.print.white_mode = 3;
    s.print.inflate_px = 4;
    if order_sheet(s, true) {
        s.view_size = [880.0, 640.0];
        s.zoom_fit();
        let stem = scene_art("white")[0]
            .file_stem()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_string();
        select_named(s, &stem);
        frame_selection(s);
        // The White panel open (on film: the garment preview paints each
        // item's box, which reads as blocks on a busy sheet).
        s.collapsed = [true, true, false, true, true, true];
        s.preview_folded = false;
        render_all_now(s);
        return;
    }
    scene_small_sheet(s);
    s.select(Some(0));
    s.collapsed = [true, true, false, true, true, true];
    s.preview_folded = true;
}

/// Headless: the White mode menu open (each mode with its description).
fn scene_white_mode_menu(s: &mut State) {
    scene_white_modes(s);
    s.open = Some("white-mode");
}

/// Headless: Ink volume open, the channels moved (bipolar sliders).
fn scene_ink_volume(s: &mut State) {
    scene_small_sheet(s);
    s.select(Some(0));
    s.print.ink_volume = [10, -15, 0, 5];
    s.print.large_drops = true;
    s.collapsed = [true, false, true, true, true, true];
    s.preview_folded = true;
}

/// A test card for the white modes: a black → white ramp on top; below, a
/// hue band with pure-white squares; a transparent margin all round.
fn white_card() -> RgbaImage {
    RgbaImage::from_fn(1200, 440, |x, y| {
        let (in_x, in_y) = ((20..1180).contains(&x), (20..420).contains(&y));
        if !(in_x && in_y) {
            return image::Rgba([0, 0, 0, 0]);
        }
        let u = (x - 20) as f32 / 1159.0;
        if y < 210 {
            let g = (u * 255.0).round() as u8;
            return image::Rgba([g, g, g, 255]);
        }
        if (x / 100) % 2 == 1 && (260..370).contains(&y) && (x % 100) > 20 && (x % 100) < 80 {
            return image::Rgba([255, 255, 255, 255]);
        }
        let h = u * 6.0;
        let f = |n: f32| {
            let k = (n + h) % 6.0;
            ((1.0 - k.min(4.0 - k).clamp(0.0, 1.0)) * 200.0) as u8
        };
        image::Rgba([f(5.0), f(3.0), f(1.0), 255])
    })
}

/// The white test card in `mode`, White layer shown.
fn white_preview(s: &mut State, mode: usize) {
    s.print.white_mode = mode;
    let mut it = Item::new("white-card (generated)", white_card(), 300.0);
    it.x_mm = 5.0;
    it.y_mm = 5.0;
    s.items.push(it);
    render_all_now(s);
    s.select(Some(0));
    s.collapsed = [true, true, false, true, true, true];
    s.set_preview(2);
}

/// Headless: Gradient (positive): darker colors get more white.
fn scene_white_gradient(s: &mut State) {
    white_preview(s, 2);
}

/// Headless: White inverse: white only on the 100 %-white patch.
fn scene_white_inverse(s: &mut State) {
    white_preview(s, 5);
}

/// A generated RGB TIFF with a "W1" spot channel: a color wheel disc on
/// transparency whose spot white is only a ring and a bar (not the disc).
pub fn spot_demo_tiff(path: &Path) {
    let (w, h) = (360u32, 360u32);
    let mut px = Vec::with_capacity((w * h * 5) as usize);
    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = (x as f32 - 180.0, y as f32 - 180.0);
            let r = (dx * dx + dy * dy).sqrt();
            let a = if r < 160.0 { 255u8 } else { 0 };
            let hue = (dy.atan2(dx) / std::f32::consts::TAU + 0.5) * 6.0;
            let f = |n: f32| {
                let k = (n + hue) % 6.0;
                ((1.0 - k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0) as u8
            };
            let ring = (100.0..140.0).contains(&r);
            let bar = dx.abs() < 20.0 && r < 100.0;
            px.extend([f(5.0), f(3.0), f(1.0), a, if ring || bar { 255 } else { 0 }]);
        }
    }
    let tif = opendtf_rip::spot::write_tiff(w, h, 5, &[2, 0], &px, Some(b"R\0G\0B\0A\0W1\0"), None);
    std::fs::write(path, tif).expect("write the demo TIFF");
}

/// Headless: a TIFF with a spot white channel in Spot channel mode, White
/// layer shown (white only on the ring and bar).
fn scene_white_spot(s: &mut State) {
    let path = std::env::temp_dir().join("opendtf-spot-white-demo.tif");
    spot_demo_tiff(&path);
    s.print.white_mode = 4;
    s.add(&[path]);
    s.items[0].w_mm = 80.0;
    s.items[0].x_mm = 5.0;
    s.items[0].y_mm = 5.0;
    render_all_now(s);
    s.select(Some(0));
    s.collapsed = [true, true, false, true, true, true];
    s.set_preview(2);
    // Room for the panel's spot notes; the canvas shows the White layer.
    s.preview_folded = true;
}

/// Headless: the wide two-item sheet, which can't print yet.
fn scene_print_too_wide(s: &mut State) {
    scene_sheet(s);
    s.print_flow = match print::prepare(
        &s.sheet_items(),
        s.roll_mm,
        s.print.mirror,
        s.print.margin_mm,
        s.print.weave(),
    ) {
        Ok(mut p) => {
            p.set_auto_cut(s.print.auto_cut);
            PrintFlow::Confirm(Box::new(p))
        }
        Err(e) => PrintFlow::Refused(e),
    };
}

/// Headless: a job mid-way (fake progress, no USB).
fn scene_printing(s: &mut State) {
    scene_small_sheet(s);
    fake_printing(s);
}

/// A job mid-way on the current sheet (fake progress, no USB).
pub fn fake_printing(s: &mut State) {
    let plan = print::Plan::example(100);
    s.print_flow = PrintFlow::Printing {
        progress: print::Progress {
            done: 37,
            total: plan.passes,
            last: "pass 37/100: -> 2944 cols, first fire at Some(3011) (window 3008..5952), 13.0 s"
                .into(),
            finished: None,
            ..Default::default()
        },
        plan,
    };
}

/// Headless: the job paused after pass 37 (fake progress, no USB).
fn scene_paused(s: &mut State) {
    scene_printing(s);
    s.usb = Some("M1630 Pro".into());
    if let Some(p) = s.print_flow.printing() {
        p.control.pause();
        p.control.set_phase(print::Phase::Paused);
    }
}

/// Headless: cancel confirmed, the safe stop running (fake, no USB).
fn scene_canceling(s: &mut State) {
    scene_printing(s);
    s.usb = Some("M1630 Pro".into());
    if let Some(p) = s.print_flow.printing() {
        p.control.cancel();
    }
}

/// Headless: ⊗ pressed: "Cancel printing?".
fn scene_cancel_confirm(s: &mut State) {
    scene_printing(s);
    s.usb = Some("M1630 Pro".into());
    s.request_cancel_print();
}

/// Headless: the carriage & film panel open from the toolbar.
fn scene_jog_menu(s: &mut State) {
    scene_small_sheet(s);
    s.usb = Some("M1630 Pro".into());
    s.link = device::Link::Ready;
    s.jog_open = true;
}

/// Headless: a failed job's error banner.
fn scene_print_error(s: &mut State) {
    scene_small_sheet(s);
    s.banner = Some(print::explain(
        "check failed: printer is not idle (run `opendtf init` first)",
    ));
}

/// Headless: the printer starting up (fake progress, no USB).
fn scene_starting(s: &mut State) {
    scene_small_sheet(s);
    s.usb = Some("M1630 Pro".into());
    s.link = device::Link::Starting { percent: 40 };
}

/// Headless: the printer needs starting and no start-up script is saved.
fn scene_need_script(s: &mut State) {
    scene_small_sheet(s);
    s.usb = Some("M1630 Pro".into());
    s.link = device::Link::NeedScript;
}

fn scene_nozzle_confirm(s: &mut State) {
    s.request_nozzle_check();
}

/// Headless: the printer menu open (moves and maintenance actions).
fn scene_maintenance(s: &mut State) {
    scene_small_sheet(s);
    s.usb = Some("M1630 Pro".into());
    s.link = device::Link::Ready;
    s.jog_open = true;
}

/// Headless: "Head cleaning" chosen: the confirmation dialog.
fn scene_clean_confirm(s: &mut State) {
    scene_small_sheet(s);
    s.usb = Some("M1630 Pro".into());
    s.link = device::Link::Ready;
    s.request_maint(print::MaintOp::Clean);
}

/// Headless: "Load ink" chosen: the confirmation dialog.
fn scene_load_ink_confirm(s: &mut State) {
    scene_small_sheet(s);
    s.usb = Some("M1630 Pro".into());
    s.link = device::Link::Ready;
    s.request_maint(print::MaintOp::LoadInk);
}

/// Headless: a head cleaning mid-way (fake progress, no USB).
fn scene_cleaning(s: &mut State) {
    scene_small_sheet(s);
    s.usb = Some("M1630 Pro".into());
    s.link = device::Link::Ready;
    s.print_flow = PrintFlow::Maintaining {
        op: print::MaintOp::Clean,
        progress: print::Progress {
            done: 375,
            total: 1000,
            last: "carriage away 3470 steps: 1561 -> ≈3404 (wipe, tray at 1550)".into(),
            finished: None,
            ..Default::default()
        },
    };
}

/// The photo with the Adjust tool: +1.45 EV, warmer, punchier, sharpened.
/// The right panel shows the Light / Color / Detail / Transform groups.
fn scene_adjust(s: &mut State) {
    adjust_with(s, 1.45);
}

/// Adjust with Light / Color / Detail folded: the Transform icon row
/// (rotate, flip, invert) with Flip H on.
fn scene_adjust_transform(s: &mut State) {
    adjust_with(s, 1.45);
    s.edit_selected(|e| e.flip_horizontal());
    render_all_now(s);
    s.folded = vec!["Light", "Color", "Detail"];
}

/// The same edits at 0 EV, to compare with `adjust`.
fn scene_adjust_ev0(s: &mut State) {
    adjust_with(s, 0.0);
}

/// Adjust with Before on: the photo without the adjustments.
fn scene_adjust_before(s: &mut State) {
    adjust_with(s, 1.45);
    s.set_compare(crate::compare::Compare::Before);
}

// ── the editing tool bar ──────────────────────────────────────────────

/// Adjust colors with two changes (the balloons photo when it's supplied):
/// the tool bar with the tool, the design, "2 changes", the status,
/// Before / Split / After, Reset adjustments and Done (After).
fn scene_toolbar_adjust(s: &mut State) {
    let real = !scene_art("editing").is_empty();
    add_photo_for(s, "editing");
    s.set_tool(Tool::Adjust);
    s.edit_selected(|e| {
        // The night test photo needs lifting to show anything.
        if real {
            e.adjust.saturation = 45.0;
        } else {
            e.adjust.exposure = 1.2;
        }
        e.adjust.contrast = 22.0;
    });
    render_all_now(s);
    s.view_size = [880.0, 640.0];
    s.zoom_fit();
}

/// The same with Before on: the photo without the adjustments, outlined
/// in amber.
fn scene_toolbar_before(s: &mut State) {
    scene_toolbar_adjust(s);
    s.set_compare(crate::compare::Compare::Before);
}

/// Split: Before left of the divider, After right.
fn scene_toolbar_split(s: &mut State) {
    scene_toolbar_adjust(s);
    s.set_compare(crate::compare::Compare::Split);
}

/// Halftone with a knockout on a black shirt: "Knockout on".
fn scene_toolbar_halftone(s: &mut State) {
    if !add_scene_art(s, "white", 200.0) {
        scene_sheet(s);
    }
    s.set_garment(Some(crate::tools::GARMENTS[0].1));
    s.set_tool(Tool::Halftone);
    s.set_knockout(Some(opendtf_rip::knockout::BLACK));
    for it in &mut s.items {
        it.process_now();
    }
    render_all_now(s);
    s.view_size = [880.0, 640.0];
    s.zoom_fit();
}

/// Split in the light theme.
fn scene_toolbar_light(s: &mut State) {
    scene_toolbar_split(s);
    light(s);
}

/// Crop: the crop controls stay in the tool bar.
fn scene_toolbar_crop(s: &mut State) {
    add_photo_for(s, "workspace");
    s.set_tool(Tool::Crop);
    s.crop = [0.1, 0.05, 0.8, 0.9];
    s.sync_crop_fields();
    render_all_now(s);
    s.view_size = [880.0, 640.0];
    s.zoom_fit();
}

/// Magic wand: its hint, Restore disabled (nothing removed yet).
fn scene_toolbar_wand(s: &mut State) {
    if !add_scene_art(s, "gang-sheet", 160.0) {
        add_photo(s);
    }
    s.set_tool(Tool::Wand);
    render_all_now(s);
    s.view_size = [880.0, 640.0];
    s.zoom_fit();
}

fn adjust_with(s: &mut State, ev: f32) {
    add_photo(s);
    s.set_tool(Tool::Adjust);
    s.edit_selected(|e| {
        e.adjust.exposure = ev;
        e.adjust.contrast = 25.0;
        e.adjust.vibrance = 40.0;
        e.adjust.temperature = 30.0;
        e.adjust.sharpen = 80.0;
    });
    render_all_now(s);
}

/// The crop tool with a box drawn on the photo.
fn scene_crop(s: &mut State) {
    add_photo(s);
    s.set_tool(Tool::Crop);
    s.crop = [0.18, 0.1, 0.6, 0.7];
    s.sync_crop_fields();
    render_all_now(s);
}

/// The crop tool with the 16:9 preset.
fn scene_crop_aspect(s: &mut State) {
    add_photo(s);
    s.set_tool(Tool::Crop);
    s.set_crop_aspect(4);
    render_all_now(s);
}

/// Overview: the select tool and the print panel (Arrange, Ink volume, …).
fn scene_overview(s: &mut State) {
    add_photo(s);
    s.edit_selected(|e| e.adjust.exposure = 1.45);
    render_all_now(s);
    s.set_tool(Tool::Select);
    s.collapsed = [false, false, true, true, true, true];
}

/// A logo on white with the white removed (flood from the border), choked 1 px.
fn scene_remove_bg(s: &mut State) {
    let logo = RgbaImage::from_fn(900, 600, |x, y| {
        let (dx, dy) = (x as f32 - 450.0, y as f32 - 300.0);
        let d = (dx * dx + dy * dy).sqrt();
        if (170.0..230.0).contains(&d) {
            image::Rgba([220, 40, 60, 255])
        } else if d < 120.0 {
            image::Rgba([30, 90, 200, 255])
        } else {
            image::Rgba([255, 255, 255, 255])
        }
    });
    let mut it = Item::new("logo-on-white.png", logo, 150.0);
    it.x_mm = 5.0;
    it.y_mm = 5.0;
    s.items.push(it);
    s.select(Some(0));
    s.set_tool(Tool::RemoveBg);
    s.bg.mode = BgMode::Flood;
    s.remove_color([255, 255, 255]);
    s.edit_selected(|e| e.choke_px = 1);
    s.message = None;
    render_all_now(s);
    s.set_preview(2); // the White layer shows the cleared background (after Done)
}

/// The corgi's cleared areas (the last item), set up as a user would on
/// this grainy studio photo: the backdrop clicked above the ears
/// (Connected, 6 %: from about 9 % the flood runs into the cream chest and
/// the white ruff), then Shift-clicked the gray floor shadow left of the
/// paws and the shadow right of the right front leg (both Connected, 6 %).
/// Choke 1 px and Remove ghost pixels clean the grain's speckle along the
/// edge of the cutout. The points and tolerances were picked on the photo;
/// [`crate::bg_tests`] checks the result.
pub fn corgi_areas(s: &mut State) {
    let i = s.items.len() - 1;
    s.select(Some(i));
    s.set_tool(Tool::RemoveBg);
    s.bg.mode = BgMode::Flood;
    for (n, (u, v)) in [(0.05, 0.05), (0.30, 0.80), (0.79, 0.80)]
        .into_iter()
        .enumerate()
    {
        s.remove_bg_at(i, u, v, false, n > 0);
        s.bg_set_tolerance(n, 6.0, true);
    }
    s.edit(|e| {
        e.choke_px = 1;
        e.solid_edges = Some(crate::edit::SOLID_EDGE_CUTOFF);
    });
    s.message = None;
}

/// The dachshund's cleared areas (the last item): Connected clicks at
/// `points` (fractions of the photo) with their tolerances (percent), then
/// `choke` px and Remove ghost pixels.
pub fn dog_areas(s: &mut State, points: &[(f32, f32, f32)], choke: u32, ghosts: bool) {
    let i = s.items.len() - 1;
    s.select(Some(i));
    s.set_tool(Tool::RemoveBg);
    s.bg.mode = BgMode::Flood;
    for (n, &(u, v, tol)) in points.iter().enumerate() {
        s.remove_bg_at(i, u, v, false, n > 0);
        s.bg_set_tolerance(n, tol, true);
    }
    s.edit(|e| {
        e.choke_px = choke;
        e.solid_edges = ghosts.then_some(crate::edit::SOLID_EDGE_CUTOFF);
    });
    s.message = None;
}

/// Two cleared areas on the logo (no scene art needed): the white page from
/// the edges and, Shift-clicked, the blue disc.
fn logo_areas(s: &mut State) {
    scene_remove_bg(s);
    s.set_preview(0);
    s.remove_bg_at(0, 0.5, 0.5, false, true);
    s.bg_set_tolerance(1, 8.0, true);
    s.message = None;
}

/// The dachshund's areas as a user would set them (picked on the photo, its
/// pixels sampled): the backdrop from the top-left corner (Connected, 12 %),
/// the floor between the front legs (18 %), the darker shadow under the
/// belly (12 %). Above about 12 % the backdrop's flood runs into the
/// collar's cream lining. Then Choke 2 px and Remove ghost pixels.
pub const DOG_AREAS: [(f32, f32, f32); 3] =
    [(0.05, 0.05, 12.0), (0.45, 0.70, 18.0), (0.44, 0.672, 12.0)];

/// Remove background with several areas: the dachshund (backdrop, floor and
/// belly shadow) in the After view when the scene art is there, else the
/// corgi, else the logo. The printer is shown connected.
fn scene_bg_removal_multi(s: &mut State) {
    s.usb = Some("M1630 Pro".into());
    s.link = device::Link::Ready;
    // A plain dark sheet behind the cutout (the grid is on by default).
    s.prefs.prefs.snap.show_grid = false;
    if add_scene_art_file(s, "background-removal", Some("dachshund.jpg"), 180.0) {
        dog_areas(s, &DOG_AREAS, 2, true);
        render_all_now(s);
        s.set_compare(crate::compare::Compare::After);
        s.zoom_fit();
        s.preview_folded = true;
    } else if add_scene_art(s, "background-removal", 160.0) {
        corgi_areas(s);
        render_all_now(s);
        s.set_compare(crate::compare::Compare::After);
        s.zoom_fit();
        // Room for the whole Cleared areas list and the Edges.
        s.preview_folded = true;
    } else {
        logo_areas(s);
        render_all_now(s);
    }
}

/// The same scene with Before selected: same areas, crop, zoom and panel,
/// so a website can fade between the two.
fn scene_bg_removal_multi_before(s: &mut State) {
    scene_bg_removal_multi(s);
    s.set_compare(crate::compare::Compare::Before);
}

/// The dachshund's cutout zoomed in on the front paws and the belly, the
/// hardest part of the cutout.
fn scene_bg_removal_zoom(s: &mut State) {
    scene_bg_removal_multi(s);
    s.view_size = [880.0, 640.0];
    if let Some(it) = s.item() {
        let (x, y, w, h) = (it.x_mm, it.y_mm, it.w_mm, it.h_mm());
        s.zoom_to_area([x + 0.20 * w, y + 0.58 * h, 0.60 * w, 0.40 * h]);
    }
}

/// The Remove background panel with its Cleared areas list (the logo:
/// works without scene art).
fn scene_remove_bg_areas(s: &mut State) {
    logo_areas(s);
    render_all_now(s);
}

/// The magic wand on the logo.
fn scene_wand(s: &mut State) {
    scene_remove_bg(s);
    s.set_tool(Tool::Wand);
}

/// The halftone tool's panel with the circle halftoned.
fn scene_halftone_panel(s: &mut State) {
    scene_halftoned(s);
    s.zoom = crate::ZOOM_100;
}

/// The eyedropper with a color picked.
fn scene_eyedropper(s: &mut State) {
    add_photo(s);
    s.set_tool(Tool::Eyedropper);
    s.pick_color(0, 0.1, 0.1);
    render_all_now(s);
}

/// The text tool after adding a text item.
fn scene_text(s: &mut State) {
    scene_sheet(s);
    s.set_tool(Tool::Text);
    s.text.color = [249, 214, 0];
    s.text.size_pt = 60.0;
    s.text_edit = rune::TextEdit::new("BIG SALE");
    s.add_text();
    render_all_now(s);
}

fn scene_rulers_off(s: &mut State) {
    scene_sheet(s);
    s.rulers = false;
}

/// The sheet zoomed in and panned right and down with the hand tool: the
/// rulers' numbers follow it (0 sits past the ruler's start).
fn scene_panned(s: &mut State) {
    scene_sheet(s);
    s.set_tool(crate::Tool::Pan);
    s.zoom = 3.0;
    s.pan = [-180.0, -120.0];
}

/// The in-window menu bar with the View menu open.
fn scene_menu_view(s: &mut State) {
    scene_sheet(s);
    s.menubar.set_open_menu(Some("menubar-menu-View"));
}

fn scene_menu_printer(s: &mut State) {
    scene_sheet(s);
    s.menubar.set_open_menu(Some("menubar-menu-Printer"));
}

fn scene_shortcuts(s: &mut State) {
    scene_sheet(s);
    s.help = Some(Help::Shortcuts);
}

fn scene_about(s: &mut State) {
    s.help = Some(Help::About);
}

fn scene_getting_started(s: &mut State) {
    s.help = Some(Help::GettingStarted);
}

/// Media: a 24 in roll with a fixed 1.5 m length, nested.
fn scene_media_roll(s: &mut State) {
    scene_sheet(s);
    s.collapsed = [true, true, true, true, true, false];
    s.set_media(|m| {
        m.roll_preset = 2;
        m.roll_length_mm = Some(1500.0);
    });
    s.zoom_fit();
}

/// Media: an A3 landscape cut sheet.
fn scene_media_sheet(s: &mut State) {
    scene_sheet(s);
    s.collapsed = [true, true, true, true, true, false];
    s.set_media(|m| {
        m.kind = MediaKind::Sheet;
        m.sheet_preset = 1;
        m.landscape = true;
    });
    s.auto_arrange();
}

/// ⌘A: everything selected.
fn scene_select_all(s: &mut State) {
    scene_sheet(s);
    s.select_all();
}

/// The user's layout: two 12.5 in photos stacked at the left edge of the
/// 13 in roll, both selected (⌘A), ready to align.
pub fn two_photos(s: &mut State) {
    let w = 12.5 * 25.4;
    let mut a = Item::new("night-bridge.jpg", night_photo(1500, 840), w);
    let mut b = Item::new("harbour-lights.jpg", night_photo(1500, 1000), w);
    b.edits.adjust.hue = 140.0;
    b.edits.adjust.vibrance = 30.0;
    a.x_mm = 0.0;
    a.y_mm = 0.0;
    b.x_mm = 0.0;
    b.y_mm = a.h_mm() + s.spacing_mm;
    s.items.push(a);
    s.items.push(b);
}

/// Two photos selected: the group box, "2 items selected", the align row.
fn scene_multi_select(s: &mut State) {
    two_photos(s);
    render_all_now(s);
    s.select_all();
}

/// After Align center: the stacked photos are already lined up with each
/// other, so the group is centered on the roll.
fn scene_align_centered(s: &mut State) {
    scene_multi_select(s);
    s.align(crate::Align::HCenter);
}

/// A marquee being dragged across two of three items.
fn scene_marquee(s: &mut State) {
    scene_sheet(s);
    let mut it = Item::new("night-bridge.jpg", night_photo(900, 600), 110.0);
    it.x_mm = 0.0;
    it.y_mm = s
        .items
        .iter()
        .map(|i| i.y_mm + i.h_mm())
        .fold(0.0, f32::max)
        + 8.0;
    s.items.push(it);
    render_all_now(s);
    s.select(None);
    s.marquee_drag(rune::Phase::Down, [100.0, 40.0], [100.0, 40.0], false);
    s.marquee_drag(rune::Phase::Move, [100.0, 40.0], [40.0, 160.0], false);
}

/// The overall look: three items, one selected, Arrange and Media open.
fn scene_polish_sheet(s: &mut State) {
    scene_sheet(s);
    let mut it = Item::new("night-bridge.jpg", night_photo(1200, 800), 150.0);
    it.x_mm = 0.0;
    it.y_mm = s
        .items
        .iter()
        .map(|i| i.y_mm + i.h_mm())
        .fold(0.0, f32::max)
        + 5.0;
    s.items.push(it);
    render_all_now(s);
    s.select(Some(2));
    s.collapsed = [false, true, true, true, true, false];
}

/// ⌘0 on a tall job: a 13 × 40 in fixed-length roll fits whole, centered.
fn scene_fit_tall(s: &mut State) {
    two_photos(s);
    s.set_media(|m| m.roll_length_mm = Some(40.0 * 25.4));
    render_all_now(s);
    s.select(None);
    // The canvas size the window measures at 1440 × 900 (the headless
    // frame doesn't report it before drawing).
    s.view_size = [820.0, 700.0];
    s.zoom_fit();
}

type Scene = (&'static str, fn(&mut State));

/// Headless: the whole order in the Print view, soft-proofed on a shirt.
fn proof_on(s: &mut State, garment: [u8; 3]) {
    if order_sheet(s, true) {
        s.view_size = [880.0, 640.0];
        s.zoom_fit();
    } else {
        scene_sheet(s);
    }
    s.set_garment(Some(garment));
    s.set_preview(1);
    s.layer = 0;
    render_all_now(s);
}

fn scene_proof_red_shirt(s: &mut State) {
    proof_on(s, crate::tools::GARMENTS[4].1);
}

fn scene_proof_black_shirt(s: &mut State) {
    proof_on(s, crate::tools::GARMENTS[0].1);
}

/// A new halftone on a black shirt: Dots from switched itself to the light
/// areas (not set by hand).
fn scene_auto_dots_dark(s: &mut State) {
    if !review_on(s, "white", Some([0x14, 0x14, 0x16])) {
        return;
    }
    s.set_tool(Tool::Halftone);
    s.halftone_live(true, |h| {
        h.pattern = 0;
        h.lpi = 30.0;
        h.knockout = true;
        h.from_light = false;
    });
    s.set_halftone(true);
    s.zoom_fit_selection();
    // Room for the panel's Dots from.
    s.preview_folded = true;
    render_all_now(s);
}

/// Snapping: a small design dragged under the lowest one on the order
/// sheet, caught by its center line and the sheet gap (smart guides with
/// distances). The art folder's absent: the test sheet.
fn scene_snap_guides(s: &mut State) {
    if !order_sheet(s, true) {
        scene_sheet(s);
    }
    s.view_size = [880.0, 640.0];
    let n = s.items.len();
    let bottom = |it: &Item| it.y_mm + it.h_mm();
    let Some(l) = (0..n).max_by(|&a, &b| bottom(&s.items[a]).total_cmp(&bottom(&s.items[b])))
    else {
        return;
    };
    let area = |it: &Item| it.w_mm * it.h_mm();
    let Some(m) = (0..n)
        .filter(|&i| i != l)
        .min_by(|&a, &b| area(&s.items[a]).total_cmp(&area(&s.items[b])))
    else {
        return;
    };
    let (lx, ly, lw, lh) = {
        let it = &s.items[l];
        (it.x_mm, it.y_mm, it.w_mm, it.h_mm())
    };
    let (mw, mh) = (s.items[m].w_mm, s.items[m].h_mm());
    // Frame the drop zone, then drag (snapping depends on the zoom).
    let top = (ly - 20.0).max(0.0);
    let left = (lx - 70.0).max(0.0);
    s.zoom_to_area([left, top, lw + 140.0, (ly + lh + mh + 40.0) - top]);
    s.select(Some(m));
    s.begin_gesture();
    let b = s.selection_bounds().unwrap_or([0.0; 4]);
    s.gesture = Some(crate::Gesture::Move {
        x: b[0],
        y: b[1],
        collapse: None,
    });
    let want = [lx + lw / 2.0 - mw / 2.0 + 1.3, ly + lh + s.spacing_mm + 1.1];
    let to = s.snap_move_to(want, false);
    s.move_selection(to[0] - b[0], to[1] - b[1]);
}

/// The same drag with the grid shown (View › Show grid).
fn scene_snap_grid(s: &mut State) {
    s.prefs.prefs.snap.show_grid = true;
    scene_snap_guides(s);
}

/// View menu: Show grid, Snap and Snap to.
fn scene_menu_snap(s: &mut State) {
    scene_sheet(s);
    s.prefs.prefs.snap.show_grid = true;
    s.menubar.set_open_menu(Some("menubar-menu-View"));
}

pub const SCENES: &[Scene] = &[
    ("snap-guides", scene_snap_guides),
    ("snap-grid", scene_snap_grid),
    ("menu-snap", scene_menu_snap),
    ("color", scene_color),
    ("color-builtin", scene_color_builtin),
    ("color-builtin-original", scene_color_builtin_original),
    ("color-reference", scene_color_reference),
    #[cfg(feature = "demo-color")]
    ("color-made-up", scene_color_made_up),
    ("photo-profile", scene_photo_profile),
    ("sheet", scene_sheet),
    ("halftone", scene_halftone),
    ("halftoned", scene_halftoned),
    ("knockout", scene_knockout),
    ("white-halftone", scene_white_halftone),
    ("photo", scene_photo),
    ("garment-order", scene_garment_order),
    ("review-halftone-dots", scene_review_halftone_dots),
    ("proof-red-shirt", scene_proof_red_shirt),
    ("proof-black-shirt", scene_proof_black_shirt),
    ("auto-dots-dark", scene_auto_dots_dark),
    ("review-halftone-lines", scene_review_halftone_lines),
    ("review-knockout-black", scene_review_knockout_black),
    ("knockout-empty", scene_knockout_empty),
    ("knockout-shirt", scene_knockout_shirt),
    ("knockout-color-picking", scene_knockout_color_picking),
    ("knockout-tune", scene_knockout_tune),
    ("knockout-tune-light", scene_knockout_tune_light),
    ("knockout-tune-black", scene_knockout_tune_black),
    ("halftone-both-dark", scene_halftone_both_dark),
    ("halftone-white-curve", scene_halftone_white_curve),
    (
        "halftone-white-curve-light",
        scene_halftone_white_curve_light,
    ),
    ("lpi-test", scene_lpi_test),
    ("lpi-test-light", scene_lpi_test_light),
    ("review-white-screen", scene_review_white_screen),
    ("photo-old", scene_photo_old),
    ("photo-original", scene_photo_original),
    ("photo-dark", scene_photo_dark),
    ("photo-dark-white", scene_photo_dark_white),
    ("print-confirm", scene_print_confirm),
    ("print-system-epson", scene_print_system_epson),
    ("print-system-m1630", scene_print_system_m1630),
    ("print-system-split", scene_print_system_split),
    ("prefs-system-printer", scene_prefs_system_printer),
    ("prefs-system-printer-one", scene_prefs_system_printer_one),
    ("prefs-profile-details", scene_prefs_profile_details),
    ("prefs-system-printer-edit", scene_prefs_system_printer_edit),
    ("prefs-printers-empty", scene_prefs_printers_empty),
    (
        "prefs-system-printer-driver",
        scene_prefs_system_printer_driver,
    ),
    (
        "prefs-system-printer-driver-all",
        scene_prefs_system_printer_driver_all,
    ),
    (
        "prefs-system-printer-driver-windows",
        scene_prefs_system_printer_driver_windows,
    ),
    ("prefs-profile-change", scene_prefs_profile_change),
    ("toolbar-m1630", scene_toolbar_m1630),
    ("toolbar-m1630-menu", scene_toolbar_m1630_menu),
    ("toolbar-epson", scene_toolbar_epson),
    ("toolbar-epson-menu", scene_toolbar_epson_menu),
    ("toolbar-epson-no-paper", scene_toolbar_epson_no_paper),
    ("toolbar-epson-printing", scene_toolbar_epson_printing),
    ("toolbar-canon", scene_toolbar_canon),
    ("toolbar-print-menu", scene_toolbar_print_menu),
    ("details-epson-mirror", scene_details_epson_mirror),
    ("details-epson-general", scene_details_epson_general),
    ("details-epson-maintenance", scene_details_epson_maintenance),
    ("details-epson-no-paper", scene_details_epson_no_paper),
    ("details-m1630", scene_details_m1630),
    ("details-m1630-maintenance", scene_details_m1630_maintenance),
    ("details-computer", scene_details_computer),
    ("details-computer-driver", scene_details_computer_driver),
    ("onboard-welcome", scene_onboard_welcome),
    ("onboard-printers", scene_onboard_printers),
    ("onboard-printers-m1630", scene_onboard_printers_m1630),
    ("station-stopped", scene_station_stopped),
    ("onboard-empty", scene_onboard_empty),
    ("onboard-search", scene_onboard_search),
    ("onboard-connect", scene_onboard_connect),
    ("onboard-media", scene_onboard_media),
    ("onboard-check", scene_onboard_check),
    ("onboard-tour", scene_onboard_tour),
    ("prefs-escp", scene_prefs_escp),
    ("prefs-escp-add", scene_prefs_escp_add),
    ("prefs-escp-details", scene_prefs_escp_details),
    ("print-escp", scene_print_escp),
    ("print-confirm-double", scene_print_confirm_double),
    ("print-confirm-fine", scene_print_confirm_fine),
    ("output-feather-dir-cutter", scene_output_feather_dir_cutter),
    ("cut-confirm", scene_cut_confirm),
    ("white-double", scene_white_double),
    ("white-modes", scene_white_modes),
    ("white-mode-menu", scene_white_mode_menu),
    ("ink-volume", scene_ink_volume),
    ("white-gradient", scene_white_gradient),
    ("white-inverse", scene_white_inverse),
    ("white-spot", scene_white_spot),
    ("print-too-wide", scene_print_too_wide),
    ("printing", scene_printing),
    ("paused", scene_paused),
    ("canceling", scene_canceling),
    ("cancel-confirm", scene_cancel_confirm),
    ("jog-menu", scene_jog_menu),
    ("print-error", scene_print_error),
    ("starting", scene_starting),
    ("need-script", scene_need_script),
    ("nozzle-confirm", scene_nozzle_confirm),
    ("maintenance", scene_maintenance),
    ("clean-confirm", scene_clean_confirm),
    ("load-ink-confirm", scene_load_ink_confirm),
    ("cleaning", scene_cleaning),
    ("adjust", scene_adjust),
    ("adjust-ev0", scene_adjust_ev0),
    ("adjust-before", scene_adjust_before),
    ("adjust-transform", scene_adjust_transform),
    ("toolbar-adjust", scene_toolbar_adjust),
    ("toolbar-before", scene_toolbar_before),
    ("toolbar-split", scene_toolbar_split),
    ("toolbar-halftone", scene_toolbar_halftone),
    ("toolbar-light", scene_toolbar_light),
    ("toolbar-crop", scene_toolbar_crop),
    ("toolbar-wand", scene_toolbar_wand),
    ("crop", scene_crop),
    ("crop-aspect", scene_crop_aspect),
    ("overview", scene_overview),
    ("wand", scene_wand),
    ("halftone-panel", scene_halftone_panel),
    ("remove-bg", scene_remove_bg),
    ("remove-bg-areas", scene_remove_bg_areas),
    ("bg-removal-multi", scene_bg_removal_multi),
    ("bg-removal-multi-before", scene_bg_removal_multi_before),
    ("bg-removal-zoom", scene_bg_removal_zoom),
    ("eyedropper", scene_eyedropper),
    ("text", scene_text),
    ("rulers-off", scene_rulers_off),
    ("panned", scene_panned),
    ("menu-view", scene_menu_view),
    ("menu-printer", scene_menu_printer),
    ("menu-help", |s| {
        scene_sheet(s);
        s.menubar.set_open_menu(Some("menubar-menu-Help"));
    }),
    ("shortcuts", scene_shortcuts),
    ("about", scene_about),
    ("getting-started", scene_getting_started),
    ("media-roll", scene_media_roll),
    ("media-sheet", scene_media_sheet),
    ("select-all", scene_select_all),
    ("multi-select", scene_multi_select),
    ("align-centered", scene_align_centered),
    ("marquee", scene_marquee),
    ("polish-sheet", scene_polish_sheet),
    ("fit-tall", scene_fit_tall),
    ("histogram-image", scene_histogram_image),
    ("histogram-luma", scene_histogram_luma),
    ("histogram-sheet", scene_histogram_sheet),
    ("histogram-print", scene_histogram_print),
    ("histogram-channel", scene_histogram_channel),
    ("histogram-editing", scene_histogram_editing),
    ("navigator", scene_navigator),
    ("projects-menu", scene_projects_menu),
    ("preset-menu", scene_preset_menu),
    ("preset-save", scene_preset_save),
    ("print-confirm-cost", scene_print_confirm_cost),
    ("cost-popover", scene_cost_popover),
    ("light-sheet", scene_light_sheet),
    ("light-adjust", scene_light_adjust),
    ("light-print-confirm", scene_light_print_confirm),
    ("light-cost", scene_light_cost),
    ("prefs", scene_prefs),
    ("prefs-light", scene_prefs_light),
    ("prefs-printer", scene_prefs_printer),
    ("prefs-driver", scene_prefs_driver),
    ("update-available", scene_update_available),
    ("prefs-behavior", scene_prefs_behavior),
    ("prefs-costs", scene_prefs_costs),
    ("welcome", scene_welcome),
    ("welcome-m1630", scene_welcome_m1630),
    ("design-only", scene_design_only),
    ("design-only-view-menu", scene_design_only_view_menu),
    ("prefs-printer-tools", scene_prefs_printer_tools),
    ("prefs-printer-tools-off", scene_prefs_printer_tools_off),
    (
        "prefs-printer-tools-driver",
        scene_prefs_printer_tools_driver,
    ),
    (
        "prefs-printer-tools-colorbox",
        scene_prefs_printer_tools_colorbox,
    ),
    (
        "prefs-printer-tools-colorbox-confirm",
        scene_prefs_printer_tools_colorbox_confirm,
    ),
    (
        "prefs-printer-tools-staged",
        scene_prefs_printer_tools_staged,
    ),
    ("prefs-driver-colorbox", scene_prefs_driver_colorbox),
    ("pricing-settings", crate::pricing::scene_settings),
    ("pricing-popover", crate::pricing::scene_popover),
    ("proof-dialog", crate::proof::scene_dialog),
    ("prefs-general", scene_prefs),
    ("prefs-appearance", |s| {
        prefs_page(s, crate::prefs::Page::Appearance)
    }),
    ("prefs-updates", scene_prefs_updates),
    ("prefs-updates-notice", scene_prefs_updates_notice),
    ("update-chip-popover", scene_update_chip_popover),
    ("whats-new-ahead", scene_whats_new_ahead),
    ("daily-offer", scene_daily_offer),
    ("travel-confirm", scene_travel_confirm),
    ("travel-done", scene_travel_done),
    ("travel-running", scene_travel_running),
    ("align-confirm", scene_align_confirm),
    ("align-pick", scene_align_pick),
    ("choke-confirm", scene_choke_confirm),
    ("choke-pick", scene_choke_pick),
    ("travel-done-pro", scene_travel_done_pro),
    ("waste-learned", scene_waste_learned),
    ("waste-dialog", scene_waste_dialog),
    ("update-waiting-print", scene_update_waiting_print),
    ("whats-new", scene_whats_new),
    ("prefs-media", |s| prefs_page(s, crate::prefs::Page::Media)),
    ("prefs-print-defaults", |s| {
        prefs_page(s, crate::prefs::Page::PrintDefaults)
    }),
    ("prefs-connection", scene_prefs_printer),
    ("prefs-connection-model", scene_prefs_printer),
    ("prefs-connection-original", |s| {
        scene_prefs_printer(s);
        // As the menu does: the M1630's print start and no cutter.
        s.set_printer_model(opendtf_protocol::model::PrinterModel::Original);
    }),
    ("model-ask", scene_model_ask),
    ("calibration-original", |s| {
        prefs_page(s, crate::prefs::Page::Calibration);
        // As the menu does: the M1630's print start and no cutter.
        s.set_printer_model(opendtf_protocol::model::PrinterModel::Original);
    }),
    ("prefs-calibration", |s| {
        prefs_page(s, crate::prefs::Page::Calibration)
    }),
    ("film-guard", |s| scene_film_edge(s, false)),
    ("out-of-reach", |s| scene_film_edge(s, true)),
    ("prefs-maintenance", |s| {
        prefs_page(s, crate::prefs::Page::Maintenance)
    }),
    ("prefs-maint-schedule", |s| scene_maint_schedule(s, false)),
    ("prefs-schedule", |s| scene_maint_schedule(s, false)),
    ("prefs-schedule-edit", |s| scene_maint_schedule(s, true)),
    ("prefs-schedule-page", |s| {
        prefs_page(s, crate::prefs::Page::Schedule)
    }),
    ("prefs-ink-waste", |s| {
        prefs_page(s, crate::prefs::Page::InkWaste);
        s.prefs.scene_section = Some(crate::prefs::Page::InkWaste);
    }),
    ("prefs-usb-ports-off", |s| scene_usb_ports(s, 0)),
    ("prefs-usb-ports", |s| scene_usb_ports(s, 1)),
    ("prefs-usb-ports-changed", |s| scene_usb_ports(s, 2)),
    ("usb-new-port", scene_usb_new_port),
    ("prefs-maint-schedule-edit", |s| {
        scene_maint_schedule(s, true)
    }),
    ("sched-heads-up", scene_sched_heads_up),
    ("sched-running", scene_sched_running),
    ("prefs-white-ink", scene_prefs_white_ink),
    ("prefs-white-ink-offline", scene_prefs_white_ink_offline),
    ("prefs-white-ink-light", |s| {
        scene_prefs_white_ink(s);
        light(s);
    }),
    ("prefs-panel", |s| prefs_page(s, crate::prefs::Page::Panel)),
    ("prefs-hot-folder", |s| {
        s.prefs.prefs.hot_folder = crate::hotfolder::HotFolder {
            on: true,
            folder: Some("/Users/me/Hot folder".into()),
            ..Default::default()
        };
        prefs_page(s, crate::prefs::Page::HotFolder)
    }),
    ("prefs-search", scene_prefs_search),
    ("shirt-size-menu", scene_shirt_size_menu),
    ("shirt-size-applied", scene_shirt_size_applied),
    ("site-shirt-before", |s| site_shirt(s, false)),
    ("site-shirt-after", |s| site_shirt(s, true)),
    ("shirt-size-order", scene_shirt_size_order),
    ("prefs-shirt-sizes", |s| {
        prefs_page(s, crate::prefs::Page::ShirtSizes)
    }),
    ("prefs-shirt-sizes-edited", scene_prefs_shirt_sizes_edited),
    ("project-unsaved", scene_project_unsaved),
    ("project-relink", scene_project_relink),
    ("project-recovery", scene_project_recovery),
    ("white-off", scene_white_off),
    ("curves", scene_curves),
    ("levels", scene_levels),
    ("color-replace", scene_color_replace),
    ("denoise", scene_denoise),
    ("upscale", scene_upscale),
    ("upscale-adjust", scene_upscale_adjust),
    ("svg-item", scene_svg_item),
    ("copies", crate::gang::scene_copies),
    ("step-repeat", crate::gang::scene_step_repeat),
    ("nest-shapes-before", crate::gang::scene_nest_before),
    ("nest-shapes", crate::gang::scene_nest_shapes),
    ("nest-boxes", crate::gang::scene_nest_boxes),
    ("nest-dialog", crate::gang::scene_nest_dialog),
    ("export-gang", crate::export::scene_gang),
    ("export-gang-light", crate::export::scene_gang_light),
    ("export-design-warning", crate::export::scene_design_warning),
    ("export-low-dpi", crate::export::scene_low_dpi),
    ("queue-printing", scene_queue_printing),
    ("queue-add-menu", scene_queue_add_menu),
    ("queue-history", scene_queue_history),
    ("queue-paused", scene_queue_paused),
    ("light-queue", |s| {
        scene_queue_printing(s);
        light(s);
    }),
    ("light-queue-paused", |s| {
        scene_queue_paused(s);
        light(s);
    }),
    ("light-queue-history", |s| {
        scene_queue_history(s);
        light(s);
    }),
    ("scroll-sep-image", |s| scroll_sep(s, 0)),
    ("scroll-sep-print", |s| scroll_sep(s, 1)),
    ("scroll-sep-w", |s| scroll_sep(s, 2)),
    ("scroll-sep-k", |s| scroll_sep(s, 3)),
    ("scroll-sep-c", |s| scroll_sep(s, 4)),
    ("scroll-sep-m", |s| scroll_sep(s, 5)),
    ("scroll-sep-y", |s| scroll_sep(s, 6)),
    ("scroll-underbase-under-color", |s| scroll_underbase(s, 0)),
    ("scroll-underbase-fill", |s| scroll_underbase(s, 1)),
    ("scroll-underbase-gradient", |s| scroll_underbase(s, 2)),
    ("scroll-knockout-black", |s| {
        scroll_knockout(s, crate::tools::GARMENTS[0].1)
    }),
    ("scroll-knockout-red", |s| {
        scroll_knockout(s, crate::tools::GARMENTS[4].1)
    }),
    ("scroll-knockout-white", |s| {
        scroll_knockout(s, crate::tools::GARMENTS[1].1)
    }),
    ("scroll-queue-printing", scene_scroll_queue_printing),
    ("scroll-queue-waiting", scene_scroll_queue_waiting),
    ("scroll-nest-before", scene_scroll_nest_before),
    ("scroll-nest-after", scene_scroll_nest_after),
];

// ── the job queue ─────────────────────────────────────────────────────

/// The sheet (the real order when `OPENDTF_SCENE_ART` is set) and three
/// jobs made from it: the whole order, the shirt designs, the florals.
/// The sheet is left as the whole order.
fn queue_jobs(s: &mut State) -> Vec<crate::queue::QueueJob> {
    let real = order_sheet(s, true);
    if !real {
        scene_small_sheet(s);
    }
    s.view_size = [820.0, 700.0];
    s.zoom_fit();
    let all = s.items.clone();
    let mut jobs = Vec::new();
    let mut take = |s: &mut State, name: &str, keep: &dyn Fn(&crate::Item) -> bool| {
        s.items = all.iter().filter(|i| keep(i)).cloned().collect();
        if s.items.is_empty() {
            s.items = all.clone();
        } else if s.items.len() != all.len() {
            s.auto_arrange();
        }
        let mut j = s.snapshot_job();
        j.info.name = name.to_string();
        jobs.push(j);
    };
    take(s, "Sunday market order", &|_| true);
    take(s, "Crew 2026 shirts", &|i| {
        i.text.is_some() || i.name.contains("tiger") || i.name.contains("butterfly")
    });
    take(s, "Florals, pockets ×24", &|i| {
        ["sunflower", "monstera", "maple", "chili", "leaf", "flower"]
            .iter()
            .any(|n| i.name.contains(n))
    });
    s.items = all;
    s.select(None);
    jobs
}

/// The printer printing job 1 of the queue at pass `done` of `total`.
fn queue_printing_now(s: &mut State, done: usize, total: usize) {
    let jobs = queue_jobs(s);
    s.usb = Some("M1630 Pro".into());
    s.link = device::Link::Ready;
    let id = jobs[0].info.id;
    for j in jobs {
        s.jobs.push(j);
    }
    s.jobs.begin(id, false);
    if let Some(a) = s.jobs.active.as_mut() {
        a.printing = true;
    }
    s.jobs.armed = true;
    let mut plan = print::Plan::example(total);
    plan.est_secs = s.jobs.jobs[0].info.est.secs;
    s.print_flow = PrintFlow::Printing {
        progress: print::Progress {
            done,
            total,
            last: format!("pass {done}/{total}: -> 2944 cols"),
            finished: None,
            ..Default::default()
        },
        plan,
    };
}

/// Headless: the queue panel while job 1 of 3 prints.
fn scene_queue_printing(s: &mut State) {
    queue_printing_now(s, 34, 120);
    s.jobs.set_film_left(Some(42.0));
    s.jobs.ui.film_field.set_value(Some(42.0));
    s.jobs.ui.open = true;
}

/// Headless: Print sheet ▾ open while printing, and the note after adding.
fn scene_queue_add_menu(s: &mut State) {
    queue_printing_now(s, 34, 120);
    let crew = s.jobs.jobs.remove(1);
    s.jobs.jobs.truncate(1);
    let wait = s.jobs.secs_before(u64::MAX, s.active_done());
    s.jobs.push(crew);
    s.jobs.ui.add_menu = true;
    s.toast(format!(
        "“Crew 2026 shirts” added to the queue: job 2 of 2, starts in ≈ {}.",
        crate::queue::fmt_min(wait)
    ));
}

/// Headless: the History tab, grouped by day.
fn scene_queue_history(s: &mut State) {
    let jobs = queue_jobs(s);
    let now = crate::queue::now_ms();
    let today = crate::queue::day_start(now);
    let hour = 3_600_000;
    let entry = |j: &crate::queue::QueueJob, ended: i64, outcome| crate::queue::HistoryEntry {
        info: j.info.clone(),
        ended,
        secs: j.info.est.secs,
        outcome,
        thumb: j.thumb.clone(),
        input: None,
    };
    use crate::queue::Outcome;
    let mut florals = jobs[2].clone();
    florals.info.print.speed = opendtf_protocol::pass::PrintSpeed::Medium;
    for e in [
        entry(
            &jobs[0],
            today - 24 * hour + 11 * hour + 40 * 60_000,
            Outcome::Printed,
        ),
        entry(
            &florals,
            today - 24 * hour + 16 * hour + 2 * 60_000,
            Outcome::Canceled {
                done: 61,
                total: 98,
            },
        ),
        entry(
            &jobs[0],
            (today + 14 * hour + 14 * 60_000).min(now - 2 * hour),
            Outcome::Printed,
        ),
        entry(
            &jobs[1],
            (today + 14 * hour + 25 * 60_000).min(now - hour),
            Outcome::Printed,
        ),
    ] {
        s.jobs.record(e);
    }
    s.usb = Some("M1630 Pro".into());
    s.link = device::Link::Ready;
    s.jobs.ui.open = true;
    s.jobs.ui.tab = crate::queue::Tab::History;
}

/// Headless: the queue stopped (the cover opened during job 2), and too
/// little film left for the rest.
fn scene_queue_paused(s: &mut State) {
    let mut jobs = queue_jobs(s);
    jobs.remove(0);
    s.usb = Some("M1630 Pro".into());
    s.link = device::Link::Ready;
    let need: f64 = jobs.iter().map(|j| j.info.film_m()).sum();
    let id = jobs[0].info.id;
    let name = jobs[0].info.name.clone();
    for j in jobs {
        s.jobs.push(j);
    }
    s.jobs
        .set_film_left(Some((need * 0.8 * 10.0).round() / 10.0));
    s.jobs.ui.film_field.set_value(s.jobs.film_left_m);
    s.jobs.begin(id, false);
    s.jobs.end(
        crate::queue::Outcome::Failed {
            done: 17,
            total: 82,
            reason: "the printer reports a blocking state (400f=0x41); cover open?".into(),
        },
        95.0,
        0.0,
        "The printer's cover was opened. The head is parked and capped. Nothing else in the \
         queue will start until you choose.",
    );
    if let Some(st) = s.jobs.stop.as_mut() {
        st.name = name;
    }
    s.jobs.ui.open = true;
}

// ── projects, presets, cost ───────────────────────────────────────────

/// A saved project with unsaved edits and a few recent projects.
fn edited_project(s: &mut State) {
    scene_sheet(s);
    s.project.path = Some("/Users/me/Prints/Spring order.odtf".into());
    s.project.mark_saved(0);
    s.project.recent = [
        "Spring order.odtf",
        "Team shirts · back.odtf",
        "Logo gang sheet.odtf",
        "Test prints.odtf",
    ]
    .iter()
    .map(|n| std::path::Path::new("/Users/me/Prints").join(n))
    .collect();
}

/// The File menu: New, Open, Open recent, Save, Save As, Embed images.
fn scene_projects_menu(s: &mut State) {
    edited_project(s);
    s.menubar.set_open_menu(Some("menubar-menu-File"));
}

/// The Output section's preset menu, with one preset of the user's own.
fn scene_preset_menu(s: &mut State) {
    scene_sheet(s);
    s.set_print(|p| p.ink_volume = [0, 5, 5, 0]);
    let _ = s.save_preset("Polyester · low bleed");
    s.collapsed = [true, true, true, true, false, true];
    s.presets.menu = true;
}

/// Naming a new preset.
fn scene_preset_save(s: &mut State) {
    scene_preset_menu(s);
    s.start_naming(crate::presets::Naming::New);
    s.presets.name_edit = rune::TextEdit::new("Hoodies · heavy white");
}

/// The print dialog with ink per channel, film, time and cost.
fn scene_print_confirm_cost(s: &mut State) {
    s.prices.per_channel = true;
    s.prices.channel_per_l = [55.0, 55.0, 55.0, 55.0, 75.0];
    s.prices.film_per_m = 1.2;
    scene_print_confirm(s);
}

/// The status bar's estimate opened: ink, film, time, cost and the prices.
fn scene_cost_popover(s: &mut State) {
    edited_project(s);
    s.cost_open = true;
}

// ── preferences, light theme ──────────────────────────────────────────

fn light(s: &mut State) {
    s.prefs.prefs.theme = crate::theme::Theme::Light;
}

fn scene_light_sheet(s: &mut State) {
    scene_sheet(s);
    light(s);
}

fn scene_light_adjust(s: &mut State) {
    scene_adjust(s);
    light(s);
}

fn scene_light_print_confirm(s: &mut State) {
    scene_print_confirm(s);
    light(s);
}

fn scene_light_cost(s: &mut State) {
    scene_cost_popover(s);
    light(s);
}

fn scene_prefs(s: &mut State) {
    // A real photo behind the dialog when one is supplied (no test art, no
    // low-resolution warning in the backdrop).
    if order_sheet(s, true) {
        s.view_size = [880.0, 640.0];
        s.zoom_fit();
    } else {
        scene_sheet(s);
    }
    s.open_prefs();
}

fn scene_prefs_light(s: &mut State) {
    scene_prefs(s);
    light(s);
    s.prefs.page = crate::prefs::Page::Appearance;
}

fn scene_prefs_printer(s: &mut State) {
    scene_prefs(s);
    s.prefs.page = crate::prefs::Page::Connection;
}

/// The status bar's update notice, open (a made-up newer release; scenes
/// never reach the network).
fn scene_update_available(s: &mut State) {
    scene_sheet(s);
    s.scene_version = Some("1.0.0");
    crate::update::seed(crate::update::Status::Available(crate::update::Release {
        tag: "v1.0.1".into(),
        html_url: "https://github.com/Astryx-Labs/opendtf/releases/tag/v1.0.1".into(),
        dmg_url: None,
        exe_url: None,
        ..Default::default()
    }));
    s.update_open = true;
}

/// A made-up release, downloaded and verified (scenes never download).
fn seed_ready_update(s: &mut State) {
    s.scene_version = Some("1.13.6");
    let r = crate::update::Release {
        tag: "v1.13.7".into(),
        html_url: "https://github.com/Astryx-Labs/opendtf/releases/tag/v1.13.7".into(),
        ..Default::default()
    };
    crate::update::seed(crate::update::Status::Available(r.clone()));
    // "Checked today at 9:12 AM".
    let now = crate::update::now_secs() as i64 * 1000;
    let nine = crate::queue::day_start(now) + (9 * 60 + 12) * 60_000;
    s.prefs.prefs.update_checked_at = (nine / 1000) as u64;
    s.updater.set(crate::updater::Stage::Ready(Box::new(
        crate::updater::Ready {
            staged: crate::update_install::Staged {
                files: Vec::new(),
                dir: std::path::PathBuf::new(),
                version: r.version().unwrap(),
            },
            release: r,
            at: 0,
        },
    )));
}

/// Settings › Updates: OpenDTF 1.13.7 downloaded and ready.
fn scene_prefs_updates(s: &mut State) {
    prefs_page(s, crate::prefs::Page::Updates);
    seed_ready_update(s);
}

/// Settings › Updates with automatic updates off: OpenDTF 1.13.7 is out.
fn scene_prefs_updates_notice(s: &mut State) {
    scene_prefs_updates(s);
    s.updater.set(crate::updater::Stage::Idle);
    s.prefs.prefs.auto_install = false;
}

/// The status bar's "Update ready" and its popover.
fn scene_update_chip_popover(s: &mut State) {
    scene_sheet(s);
    seed_ready_update(s);
    s.update_open = true;
}

/// "Update after printing": a job prints, the update waits.
fn scene_update_waiting_print(s: &mut State) {
    scene_printing(s);
    s.usb = Some("M1630 Pro".into());
    s.link = device::Link::Ready;
    seed_ready_update(s);
    s.update_open = true;
}

/// "Start the day with Full maintenance?" on the day's first connect.
fn scene_daily_offer(s: &mut State) {
    scene_sheet(s);
    s.usb = Some("M1630 Pro".into());
    s.link = device::Link::Ready;
    let now = crate::queue::now_ms() / 1000;
    s.prefs.prefs.maint_history = vec![crate::schedule::HistoryEntry {
        at: now - 86_400 - 3_600,
        what: "Nozzle check (Printer menu)".into(),
        outcome: crate::schedule::Outcome::Done,
        note: String::new(),
    }];
    s.daily_open = true;
}

/// Settings › Maintenance with a learned waste bottle at 84 %.
fn scene_waste_learned(s: &mut State) {
    prefs_page(s, crate::prefs::Page::InkWaste);
    let now = crate::queue::now_ms() / 1000;
    s.prefs.prefs.waste = crate::waste::Waste {
        since: now - 4 * 86_400,
        cleans: 14,
        flushes: 2,
        loads: 1,
        pump_s: 14.0 * crate::waste::CLEAN_PUMP_S + 2.0 * crate::waste::FLUSH_PUMP_S + 5.0,
        rate: Some(0.84 / (14.0 * 18.3 + 2.0 * 23.3 + 5.0)),
        learned: 2,
        warn_pct: 80,
        ..Default::default()
    };
}

/// "How full was the bottle?"
fn scene_waste_dialog(s: &mut State) {
    prefs_page(s, crate::prefs::Page::InkWaste);
    let now = crate::queue::now_ms() / 1000;
    for _ in 0..14 {
        s.prefs
            .prefs
            .waste
            .add(crate::print::MaintOp::Clean, now - 86_400);
    }
    s.prefs
        .prefs
        .waste
        .add(crate::print::MaintOp::PowerFlush, now);
    s.waste_answer = Some(Some(2));
}

/// Settings › Calibration with the travel dialog's result (Ben's numbers).
fn scene_travel_done(s: &mut State) {
    prefs_page(s, crate::prefs::Page::Calibration);
    s.travel_ui = Some(crate::travel_ui::TravelUi::Done(
        opendtf_usb::travel::TravelOutcome {
            last_clear: Some(12_000),
            stopped: Some("carriage stopped at 12030, target 12100".into()),
            max_travel: Some(11_970),
            returned: Ok(()),
        },
    ));
}

/// The travel walk under way (the step log line the dialog reads).
fn scene_travel_running(s: &mut State) {
    prefs_page(s, crate::prefs::Page::Calibration);
    s.usb = Some("M1630 Pro".into());
    s.link = device::Link::Ready;
    let progress = crate::print::Progress {
        last: "clear at 11830 (400f=0x19)".into(),
        ..Default::default()
    };
    s.print_flow = crate::PrintFlow::Manual {
        op: crate::print::ManualOp::MeasureTravel,
        progress,
    };
    s.travel_ui = Some(crate::travel_ui::TravelUi::Running { stopping: false });
}

/// The result of a real walk on an M1630 Pro (2026-12-25): OpenDTF's
/// limit reached, no end found.
fn scene_travel_done_pro(s: &mut State) {
    prefs_page(s, crate::prefs::Page::Calibration);
    s.travel_ui = Some(crate::travel_ui::TravelUi::Done(
        opendtf_usb::travel::TravelOutcome {
            last_clear: Some(13_929),
            stopped: None,
            max_travel: Some(13_899),
            returned: Ok(()),
        },
    ));
}

/// The High alignment test's print confirmation.
fn scene_align_confirm(s: &mut State) {
    scene_sheet(s);
    s.usb = Some("M1630 Pro".into());
    s.link = device::Link::Ready;
    s.print_flow = crate::PrintFlow::Confirm(Box::new(crate::print::align_test_job(
        opendtf_protocol::pass::PrintSpeed::High,
        0,
    )));
}

/// "Which block's lines are straight?" with −8 picked.
fn scene_align_pick(s: &mut State) {
    scene_sheet(s);
    s.align_printed(opendtf_protocol::pass::PrintSpeed::High, 0);
    s.align_choose(-8);
}

/// The travel dialog's confirmation.
fn scene_travel_confirm(s: &mut State) {
    prefs_page(s, crate::prefs::Page::Calibration);
    s.travel_ui = Some(crate::travel_ui::TravelUi::Confirm { at_printer: true });
}

/// What's new from the update notice, before installing.
fn scene_whats_new_ahead(s: &mut State) {
    scene_whats_new(s);
    seed_ready_update(s);
    if let Some(w) = &mut s.whats_new {
        w.ahead = true;
    }
}

/// The first launch after an update: "What's new in OpenDTF 1.13.7".
fn scene_whats_new(s: &mut State) {
    scene_sheet(s);
    s.whats_new = Some(crate::updater::WhatsNew {
        version: "1.13.7".into(),
        from: "1.13.6".into(),
        notes: "## Fixes
                - The queue keeps its order after a restart.
                - Text tool: faster redraws for long lines.
                **Full Changelog**: https://github.com/Astryx-Labs/opendtf/compare/v1.13.6...v1.13.7"
            .into(),
        html_url: "https://github.com/Astryx-Labs/opendtf/releases/tag/v1.13.7".into(),
        ahead: false,
    });
}

/// Settings → Printers → M1630 with the Windows driver switch (shown on any OS here),
/// without the printer profile card so the switch fits in the picture.
fn scene_prefs_driver(s: &mut State) {
    scene_prefs_printer(s);
    crate::driver::demo();
}

fn scene_prefs_behavior(s: &mut State) {
    scene_prefs(s);
    s.prefs.page = crate::prefs::Page::General;
}

/// Settings on one page.
fn prefs_page(s: &mut State, page: crate::prefs::Page) {
    scene_prefs(s);
    s.prefs_open_page(page);
}

// ── USB ports (Windows) ───────────────────────────────────────────────

/// Settings › M1630's USB cards: 0 the setting off, 1 on with port 7
/// for OpenDTF and port 3 for Colorbox, 2 port 7's driver changed.
fn scene_usb_ports(s: &mut State, which: u8) {
    use crate::driver::DriverKind;
    use crate::usb_ports::{PortUse, demo_ports};
    scene_prefs_printer(s);
    crate::driver::demo_with(|d| {
        d.kind = Some(if which == 2 {
            DriverKind::Lancelot
        } else {
            DriverKind::OpenDtf
        })
    });
    s.prefs.ports_open = true;
    // The printer is in port 7: shown as connected.
    s.usb = Some("M1630 Pro".into());
    s.link = device::Link::Ready;
    s.prefs.prefs.usb_ports.on = which > 0;
    let ports = demo_ports(if which == 2 {
        DriverKind::Lancelot
    } else {
        DriverKind::OpenDtf
    });
    s.prefs
        .prefs
        .usb_ports
        .set(&ports[0].path, "Port 7", PortUse::OpenDtf);
    s.prefs
        .prefs
        .usb_ports
        .set(&ports[1].path, "Port 3", PortUse::Colorbox);
    // The drift line was "already told" so the status bar stays as it is.
    s.port_drift_told.push(ports[0].path.clone());
    crate::usb_ports::demo(ports);
}

/// The printer on a port it has never used (a USB hub's), on Lancelot's driver.
fn scene_usb_new_port(s: &mut State) {
    use crate::driver::DriverKind;
    scene_sheet(s);
    let mut ports = crate::usb_ports::demo_ports(DriverKind::OpenDtf);
    ports[0].present = false;
    ports.insert(
        0,
        crate::usb_ports::Port {
            path: "PCIROOT(0)#PCI(1400)#USBROOT(0)#USB(1)#USB(2)".into(),
            label: "Port 2 · hub 3".into(),
            present: true,
            kind: DriverKind::Lancelot,
        },
    );
    s.prefs.prefs.usb_ports.on = true;
    s.prefs
        .prefs
        .usb_ports
        .set(&ports[1].path, "Port 7", crate::usb_ports::PortUse::OpenDtf);
    s.prefs.prefs.usb_ports.set(
        &ports[2].path,
        "Port 3",
        crate::usb_ports::PortUse::Colorbox,
    );
    crate::usb_ports::demo(ports);
    s.port_prompt = Some("PCIROOT(0)#PCI(1400)#USBROOT(0)#USB(1)#USB(2)".into());
}

// ── scheduled maintenance ─────────────────────────────────────────────

/// Scheduled maintenance on, with a few days of history; `edit` opens the
/// schedule's editor.
fn maint_schedule_prefs(s: &mut State) {
    use crate::schedule::{HistoryEntry, Outcome};
    let now = chrono::Local::now().timestamp();
    s.prefs.prefs.maint_schedule_on = true;
    s.prefs.prefs.maint_schedules = vec![crate::schedule::Schedule {
        last_slot: now,
        ..Default::default()
    }];
    let h = |ago_h: i64, what: &str, outcome| HistoryEntry {
        at: now - ago_h * 3600,
        what: what.into(),
        outcome,
        note: String::new(),
    };
    let sched = "Scheduled: Head clean → Nozzle check → Feed 100 mm";
    s.prefs.prefs.maint_history = vec![
        h(2, sched, Outcome::Done),
        h(14, sched, Outcome::RanLate),
        h(26, sched, Outcome::Missed),
        h(31, "Head cleaning (Printer menu)", Outcome::Done),
        h(38, sched, Outcome::Done),
    ];
}

fn scene_maint_schedule(s: &mut State, edit: bool) {
    maint_schedule_prefs(s);
    prefs_page(s, crate::prefs::Page::Schedule);
    if edit {
        s.sched_edit = Some(0);
    }
}

fn scene_sched_heads_up(s: &mut State) {
    scene_sheet(s);
    s.usb = Some("M1630 Pro".into());
    s.link = device::Link::Ready;
    maint_schedule_prefs(s);
    let now = chrono::Local::now().timestamp();
    s.sched = crate::schedule::Phase::HeadsUp {
        idx: 0,
        slot: now,
        since: now,
        until: now + 42,
    };
}

fn scene_sched_running(s: &mut State) {
    scene_sheet(s);
    s.usb = Some("M1630 Pro".into());
    s.link = device::Link::Ready;
    maint_schedule_prefs(s);
    s.sched = crate::schedule::Phase::Running {
        idx: 0,
        what: "Scheduled: Head clean → Nozzle check → Feed 100 mm".into(),
        steps: crate::schedule::run_steps(&s.prefs.prefs.maint_schedules[0].steps),
        next: 1,
        started: true,
        late: false,
        stop: false,
        at: 0,
    };
}

// ── shirt sizes ───────────────────────────────────────────────────────

/// The order sheet with the tiger selected (the procedural sheet's circle
/// without the scene art), framed with room for an Adult 4X box.
fn shirt_sheet(s: &mut State) {
    if order_sheet(s, true) {
        select_named(s, "tiger");
    } else {
        scene_sheet(s);
    }
    s.view_size = [880.0, 640.0];
    if let Some(it) = s.item() {
        let (x, y) = (it.x_mm, it.y_mm);
        s.zoom_to_area([x - 40.0, y - 150.0, 420.0, 600.0]);
    }
}

/// Shirt size ▾ open over the tiger, Adult L hovered: the dashed box and
/// what the tiger becomes.
fn scene_shirt_size_menu(s: &mut State) {
    shirt_sheet(s);
    s.toggle_shirt_menu();
    s.shirt.tab = 0;
    s.shirt.hover = Some((0, 2));
}

/// The tiger after Shirt size › Adult L.
fn scene_shirt_size_applied(s: &mut State) {
    shirt_sheet(s);
    s.apply_shirt_size(0, 2);
    render_all_now(s);
}

/// For the website: the tiger alone near the top of the sheet, before and
/// after Shirt size › Adult L, same framing (room for the larger size, so
/// nothing overlaps).
fn site_shirt(s: &mut State, applied: bool) {
    shirt_sheet(s);
    s.items.retain(|i| i.name.starts_with("tiger"));
    if let Some(it) = s.items.first_mut() {
        it.x_mm = 40.0;
        it.y_mm = 20.0;
    }
    select_named(s, "tiger");
    s.message = None;
    if applied {
        s.apply_shirt_size(0, 2);
    }
    render_all_now(s);
    s.zoom_to_area([0.0, 0.0, 330.0, 360.0]);
}

/// One copy per size… with the approved mock's order: Youth M 2, Adult M 3,
/// Adult L 5, Adult XL 2, Adult 2X 2 (14 copies in 5 sizes).
fn scene_shirt_size_order(s: &mut State) {
    shirt_sheet(s);
    s.open_size_order();
    for (g, si, q) in [(1, 2, 2), (0, 1, 3), (0, 2, 5), (0, 3, 2), (0, 4, 2)] {
        s.set_order_qty(g, si, q);
    }
}

/// Settings › Media & layout › Shirt sizes, edited: Youth XL widened to 11.5 in and a
/// Toddler group added.
fn scene_prefs_shirt_sizes_edited(s: &mut State) {
    prefs_page(s, crate::prefs::Page::ShirtSizes);
    s.commit_shirt_value(1, 4, 0, Some(11.5));
    s.add_shirt_group();
    *s.shirt.group_name(2) = rune::TextEdit::new("Toddler");
    s.shirt_group_renamed(2);
    for (n, (name, w, h)) in [
        ("Toddler 2T", 7.0, 8.0),
        ("Toddler 3T", 7.5, 8.5),
        ("Toddler 4T", 8.0, 9.0),
    ]
    .into_iter()
    .enumerate()
    {
        s.add_shirt_size(2);
        *s.shirt.name(2, n) = rune::TextEdit::new(name);
        s.shirt_name_changed(2, n);
        s.commit_shirt_value(2, n, 0, Some(w));
        s.commit_shirt_value(2, n, 1, Some(h));
    }
    s.sync_shirt_fields(true);
}

/// Settings › Maintenance on a started, idle printer: the Lancelot defaults,
/// sent at 6:52 PM today.
fn scene_prefs_white_ink(s: &mut State) {
    prefs_page(s, crate::prefs::Page::InkWaste);
    s.usb = Some("M1630 Pro".into());
    s.link = device::Link::Ready;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    let at = crate::queue::day_start(now) + (18 * 60 + 52) * 60_000;
    if let Ok(mut d) = s.device.lock() {
        d.link = device::Link::Ready;
        d.name = Some("M1630 Pro".into());
        d.white_sent = Some((s.prefs.prefs.white_ink.timing(), at));
    }
}

/// Settings › Maintenance with the printer off: the stirring changed (every
/// 20 min, "Changed" and "Reset"), 200 s typed for the circulation run
/// (refused, red), saved for the next start-up.
fn scene_prefs_white_ink_offline(s: &mut State) {
    prefs_page(s, crate::prefs::Page::InkWaste);
    s.link = device::Link::Absent;
    s.commit_white_field(crate::prefs::W_STIR_EVERY, Some(20.0));
    s.commit_white_field(crate::prefs::W_LOOP_FOR, Some(200.0));
}

/// Settings with a search typed in the sidebar.
fn scene_prefs_search(s: &mut State) {
    scene_prefs(s);
    s.prefs.query = rune::TextEdit::new("clean");
    s.prefs_query_changed();
}

/// First launch of a new install: "Welcome to OpenDTF" (which printer do
/// you use?), M1630 Pro preselected.
fn scene_welcome(s: &mut State) {
    s.welcome = Some(true);
}

/// Board 44: the onboarding's made-up first launch (an M1630 on USB, the
/// ET-2803 and an HP on the network, a Canon on this computer).
fn seed_onboard(s: &mut State) {
    let f = |name: &str, ip: [u8; 4]| opendtf_protocol::netfind::Found {
        name: name.into(),
        model: name.into(),
        addr: std::net::Ipv4Addr::from(ip),
        services: vec!["_pdl-datastream._tcp".into()],
        raw_port: Some(9100),
    };
    s.welcome = Some(true);
    s.sys.fake = Some(vec![opendtf_rip::sysprint::os::SystemPrinter {
        name: "Canon_G3070_series".into(),
        description: "Canon G3070 series".into(),
        default: true,
        state: opendtf_rip::sysprint::os::PrinterState::Ready,
    }]);
    s.escp.fake_found = Some(vec![
        f("EPSON ET-2800 Series", [192, 168, 1, 72]),
        f("HP OfficeJet Pro 9015e", [192, 168, 1, 41]),
    ]);
    s.escp.fake_usb = Some(Vec::new());
    s.escp.fake_status = Some(std::collections::HashMap::new());
    s.open_onboarding_first();
    if let Some(o) = s.onboard.as_mut() {
        o.fake_m1630 = Some(true);
    }
}

fn scene_onboard_welcome(s: &mut State) {
    seed_onboard(s);
}

fn scene_onboard_printers(s: &mut State) {
    seed_onboard(s);
    s.onboard_next();
}

/// The Printers step with only a Lancelot M1630 found over USB: "Which
/// M1630 is it?" and its two cards (site screenshot; no network rows).
fn scene_onboard_printers_m1630(s: &mut State) {
    seed_onboard(s);
    s.sys.fake = Some(Vec::new());
    s.escp.fake_found = Some(Vec::new());
    if let Some(o) = s.onboard.as_mut() {
        o.fake_m1630 = Some(true);
    }
    s.onboard_next();
}

fn scene_onboard_empty(s: &mut State) {
    seed_onboard(s);
    s.sys.fake = Some(Vec::new());
    s.escp.fake_found = Some(Vec::new());
    if let Some(o) = s.onboard.as_mut() {
        o.fake_m1630 = Some(false);
    }
    s.onboard_next();
}

fn scene_onboard_search(s: &mut State) {
    scene_onboard_printers(s);
    s.set_onboard_step(crate::onboard::Step::Search);
    if let Some(o) = s.onboard.as_mut() {
        o.query = rune::TextEdit::new("et-28");
    }
    s.onboard_pick("epson-et2800");
}

/// After Add 3 printers: Media & ink (then First check).
fn scene_onboard_media(s: &mut State) {
    scene_onboard_printers(s);
    s.onboard_next();
    s.set_onboard_step(crate::onboard::Step::Media);
}

fn scene_onboard_check(s: &mut State) {
    scene_onboard_media(s);
    s.set_onboard_step(crate::onboard::Step::Check);
    s.message = Some("Would send 12 KB to EPSON ET-2800 Series at 192.168.1.72:9100.".into());
}

/// Connect, as Windows shows it for an M1630 on the Lancelot driver.
fn scene_onboard_connect(s: &mut State) {
    crate::driver::demo_with(|d| {
        d.kind = Some(crate::driver::DriverKind::Lancelot);
    });
    scene_onboard_printers(s);
    s.onboard_next();
    s.set_onboard_step(crate::onboard::Step::Connect);
}

/// Done: the three-point tour over the window.
fn scene_onboard_tour(s: &mut State) {
    scene_sheet(s);
    s.items.clear();
    s.open_quick_tour();
}

/// The same with the original M1630 (alpha) chosen.
fn scene_welcome_m1630(s: &mut State) {
    s.welcome_choose(crate::view_printer_tools::WelcomeCard::Printer(
        opendtf_protocol::model::PrinterModel::Original,
    ));
}

/// Design only (Settings › General › Printer tools off): no printer menu, status or
/// queue; Export… in place of Print sheet.
fn design_only(s: &mut State) {
    s.prefs.prefs.printer_tools = false;
    s.usb = None;
    s.link = device::Link::Absent;
}

fn scene_design_only(s: &mut State) {
    scene_sheet(s);
    design_only(s);
}

/// Design only, the View menu open (Show printer tools unchecked).
fn scene_design_only_view_menu(s: &mut State) {
    scene_design_only(s);
    s.menubar.set_open_menu(Some("menubar-menu-View"));
}

/// Settings › General › Printer tools, on (the M1630 Pro's tools shown).
fn scene_prefs_printer_tools(s: &mut State) {
    prefs_page(s, crate::prefs::Page::PrinterTools);
}

/// Settings › General › Printer tools, off: the Printer section hidden, with a note.
fn scene_prefs_printer_tools_off(s: &mut State) {
    scene_prefs_printer_tools(s);
    design_only(s);
}

/// Settings › General › Printer tools on Windows (shown on any OS here) with the
/// printer still on the Lancelot driver: "Install driver…".
fn scene_prefs_printer_tools_driver(s: &mut State) {
    scene_prefs_printer_tools(s);
    crate::driver::demo();
}

/// The switch stopped before Windows was asked: Colorbox holds the printer.
fn scene_prefs_printer_tools_colorbox(s: &mut State) {
    scene_prefs_printer_tools(s);
    demo_colorbox();
}

fn demo_colorbox() {
    crate::driver::demo_with(|d| {
        d.kind = Some(crate::driver::DriverKind::NotPlugged);
        d.colorbox = Some(crate::driver::Colorbox::Open);
        d.note = Some(crate::driver::COLORBOX_OPEN_NOTE.into());
    });
}

/// "Close Colorbox?" over Settings › General › Printer tools.
fn scene_prefs_printer_tools_colorbox_confirm(s: &mut State) {
    scene_prefs_printer_tools_colorbox(s);
    s.driver_close_confirm = true;
}

/// The printer unplugged, OpenDTF's driver already staged: nothing to do.
fn scene_prefs_printer_tools_staged(s: &mut State) {
    scene_prefs_printer_tools(s);
    crate::driver::demo_with(|d| {
        d.kind = Some(crate::driver::DriverKind::NotPlugged);
        d.staged = true;
    });
}

/// Settings › M1630 with Colorbox holding the printer.
fn scene_prefs_driver_colorbox(s: &mut State) {
    scene_prefs_printer(s);
    demo_colorbox();
}

fn scene_prefs_costs(s: &mut State) {
    scene_prefs(s);
    s.prefs_open_page(crate::prefs::Page::Costs);
}

fn scene_project_unsaved(s: &mut State) {
    edited_project(s);
    s.project.prompt = Some(crate::project::After::New);
}

/// Opened a project whose images moved.
fn scene_project_relink(s: &mut State) {
    scene_sheet(s);
    s.project.path = Some("/Users/me/Prints/Spring order.odtf".into());
    for (i, n) in ["front-logo.png", "sleeve-text.tif"].iter().enumerate() {
        s.project.relink.push(crate::project::Missing {
            index: i,
            item: crate::project::ItemFile {
                name: n.to_string(),
                path: Some(std::path::Path::new("/Volumes/Art drive/Spring").join(n)),
                ..Default::default()
            },
        });
    }
}

/// Launch after a crash: the recovery offer.
fn scene_project_recovery(s: &mut State) {
    scene_sheet(s);
    let mut f = s
        .project_file(None, crate::project::Embed::Never)
        .expect("project");
    f.recovered_from = Some("/Users/me/Prints/Spring order.odtf".into());
    s.new_project();
    s.message = None;
    s.project.recovery = Some(crate::project::Recovery {
        file: f,
        saved_at: Some(std::time::SystemTime::now() - std::time::Duration::from_secs(240)),
    });
}

/// The White section with white switched off (light garments).
fn scene_white_off(s: &mut State) {
    scene_sheet(s);
    s.set_print(|p| p.white_off = true);
    render_all_now(s);
    s.collapsed = [true, true, false, true, true, true];
    s.set_preview(1);
}

// ── image tools (curves, levels, color replace, denoise, upscale, SVG) ──

/// The photo with an S-curve on RGB and a lifted blue channel: the
/// Curves group with its graph over the histogram (Light and Levels folded).
fn scene_curves(s: &mut State) {
    use opendtf_rip::edit::Curve;
    let real = !scene_art("editing").is_empty();
    if order_sheet(s, true) {
        s.view_size = [880.0, 640.0];
        s.zoom_fit();
        let stem = scene_art("editing")[0]
            .file_stem()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_string();
        select_named(s, &stem);
        frame_selection(s);
    } else {
        add_photo_for(s, "editing");
    }
    s.set_tool(Tool::Adjust);
    s.edit_selected(|e| {
        // The night test photo needs lifting; a real daylight photo only the
        // S-curve (exposure would wash it out).
        e.adjust.exposure = if real { 0.0 } else { 1.0 };
        e.adjust.curves[0] =
            Curve::from_points(&[[0.0, 0.0], [0.25, 0.17], [0.62, 0.74], [1.0, 1.0]]);
        e.adjust.curves[3] = Curve::from_points(&[[0.0, 0.06], [0.5, 0.58], [1.0, 1.0]]);
    });
    s.tools.curve_ch = 0;
    s.tools.curve_grab = Some(2);
    s.preview_folded = true;
    s.folded = vec!["Light", "Levels"];
    render_all_now(s);
}

/// Levels on the photo: input range tightened, midtones lifted, the red
/// channel's output capped (Light folded).
fn scene_levels(s: &mut State) {
    add_photo(s);
    s.set_tool(Tool::Adjust);
    s.edit_selected(|e| {
        e.adjust.levels[0].in_black = 12.0;
        e.adjust.levels[0].in_white = 150.0;
        e.adjust.levels[0].gamma = 1.35;
        e.adjust.levels[1].out_white = 235.0;
    });
    s.tools.levels_ch = 0;
    s.preview_folded = true;
    s.folded = vec!["Light"];
    render_all_now(s);
}

/// A logo whose red ring is replaced with green through a soft mask (its
/// anti-aliased edge blends); the Replace color group open.
fn scene_color_replace(s: &mut State) {
    let logo = RgbaImage::from_fn(900, 600, |x, y| {
        let (dx, dy) = (x as f32 - 450.0, y as f32 - 300.0);
        let d = (dx * dx + dy * dy).sqrt();
        // Anti-aliased ring and disc on white.
        let ring = (1.0 - ((d - 200.0).abs() - 30.0).clamp(0.0, 1.0)).clamp(0.0, 1.0);
        let disc = (120.0 - d).clamp(0.0, 1.0);
        let mut c = [255.0f32, 255.0, 255.0];
        for (i, v) in c.iter_mut().enumerate() {
            *v = *v * (1.0 - ring) + [220.0, 40.0, 60.0][i] * ring;
            *v = *v * (1.0 - disc) + [30.0, 90.0, 200.0][i] * disc;
        }
        image::Rgba([c[0] as u8, c[1] as u8, c[2] as u8, 255])
    });
    let mut it = Item::new("logo-red-ring.png", logo, 150.0);
    it.x_mm = 5.0;
    it.y_mm = 5.0;
    s.items.push(it);
    s.select(Some(0));
    s.set_tool(Tool::Adjust);
    s.tools.pick = crate::tools::Pick::ReplaceFrom;
    s.pick_replace(0, 0.5 + 200.0 / 900.0, 0.5);
    s.edit_selected(|e| {
        if let Some(r) = &mut e.color_replace {
            r.to = Some([40, 170, 90]);
            r.fuzz = 35.0;
        }
    });
    s.message = None;
    s.preview_folded = true;
    s.folded = vec!["Light", "Levels", "Curves", "Color"];
    s.zoom = 3.0;
    render_all_now(s);
}

/// Denoise on a grainy photo (Detail group open).
fn scene_denoise(s: &mut State) {
    let mut seed = 7u32;
    let mut img = night_photo(1200, 800);
    for p in img.pixels_mut() {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        let n = ((seed >> 16) % 41) as i32 - 20;
        for c in &mut p.0[..3] {
            *c = (*c as i32 + n).clamp(0, 255) as u8;
        }
    }
    let mut it = Item::new("grainy-night.png", img, 240.0);
    it.x_mm = 5.0;
    it.y_mm = 5.0;
    s.items.push(it);
    s.select(Some(0));
    s.set_tool(Tool::Adjust);
    s.edit_selected(|e| {
        e.denoise = Some(opendtf_rip::edit::Denoise {
            strength: 70.0,
            radius: 3.0,
        })
    });
    s.preview_folded = true;
    s.folded = vec!["Light", "Levels", "Curves", "Color", "Replace color"];
    s.zoom = 4.0;
    render_all_now(s);
}

/// Low-resolution art (240 × 160 px at 100 mm, 61 dpi): hard-edged
/// shapes that print jagged without an upscale.
fn low_res_art() -> RgbaImage {
    RgbaImage::from_fn(240, 160, |x, y| {
        let (fx, fy) = (x as f32, y as f32);
        let d = ((fx - 80.0).powi(2) + (fy - 80.0).powi(2)).sqrt();
        if d < 55.0 {
            image::Rgba([230, 60, 40, 255])
        } else if (fx - 150.0).abs() + (fy - 80.0).abs() < 60.0 && fx > 120.0 {
            image::Rgba([250, 200, 30, 255])
        } else if fy > 135.0 && fx > 20.0 && fx < 220.0 {
            image::Rgba([30, 70, 160, 255])
        } else {
            image::Rgba([0, 0, 0, 0])
        }
    })
}

fn add_low_res(s: &mut State) {
    let mut it = Item::new("low-res-logo.png", low_res_art(), 100.0);
    it.x_mm = 5.0;
    it.y_mm = 5.0;
    s.items.push(it);
    s.select(Some(0));
}

/// The item panel's Upscale: "To 300 dpi" on 61 dpi art (61 → 300 dpi),
/// zoomed in on the smooth enlarged edges.
fn scene_upscale(s: &mut State) {
    add_low_res(s);
    s.upscale_to_target(360);
    s.message = None;
    render_all_now(s);
    s.set_tool(Tool::Select);
    s.collapsed = [false, true, true, true, true, true];
    s.zoom = 5.0;
    s.set_preview(0);
}

/// The Adjust panel's Resolution group with a 4× upscale.
fn scene_upscale_adjust(s: &mut State) {
    add_low_res(s);
    s.set_upscale(4.0);
    s.message = None;
    s.set_tool(Tool::Adjust);
    s.preview_folded = true;
    s.folded = vec![
        "Light",
        "Levels",
        "Curves",
        "Color",
        "Replace color",
        "Detail",
    ];
    s.zoom = 5.0;
    render_all_now(s);
}

/// The SVG the svg-item scene loads (a badge with text).
pub const SCENE_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="288" height="144" viewBox="0 0 288 144">
  <rect x="6" y="6" width="276" height="132" rx="22" fill="#1e5ac8"/>
  <circle cx="72" cy="72" r="44" fill="#f9d600" stroke="#111" stroke-width="3"/>
  <path d="M52 72 l14 14 l28 -30" fill="none" stroke="#111" stroke-width="8" stroke-linecap="round" stroke-linejoin="round"/>
  <text x="132" y="86" font-family="Helvetica, Arial, sans-serif" font-size="40" font-weight="bold" fill="#ffffff">DTF</text>
</svg>"##;

/// An SVG loaded through the normal Add path, then resized to 2.5× its
/// natural width: re-rasterized at 600 dpi, so it's sharp at the new size.
fn scene_svg_item(s: &mut State) {
    let dir = std::env::temp_dir().join("opendtf-scenes");
    std::fs::create_dir_all(&dir).ok();
    let p = dir.join("badge.svg");
    std::fs::write(&p, SCENE_SVG).ok();
    s.add(&[p]);
    if s.items.is_empty() {
        return;
    }
    let w = s.items[0].w_mm * 2.5;
    s.set_width(w, true);
    s.message = None;
    render_all_now(s);
    s.set_tool(Tool::Select);
    s.collapsed = [false, true, true, true, true, true];
    s.zoom = 3.0;
    s.set_preview(0);
}

/// The canvas size the window measures at 1440 × 900 (the headless frame
/// doesn't report it before drawing): the navigator's rectangle needs it.
const VIEW: [f32; 2] = [820.0, 792.0];

/// The edited night photo selected, Image mode (the default): the Preview
/// panel's RGB histogram with its luminance outline and clipping readouts.
fn scene_histogram_image(s: &mut State) {
    add_photo(s);
    s.edit_selected(|e| {
        e.adjust.exposure = 1.2;
        e.adjust.contrast = 20.0;
        e.adjust.vibrance = 30.0;
    });
    render_all_now(s);
    s.view_size = VIEW;
    s.zoom_fit();
}

/// The same with the histogram in Luminance.
fn scene_histogram_luma(s: &mut State) {
    scene_histogram_image(s);
    s.hist_mode = crate::HistMode::Luma;
}

/// Nothing selected: the whole sheet's histogram (three items).
fn scene_histogram_sheet(s: &mut State) {
    scene_polish_sheet(s);
    s.select(None);
    s.view_size = VIEW;
    s.zoom_fit();
}

/// Print mode: the ink bars, total and max ink against the limit.
fn scene_histogram_print(s: &mut State) {
    scene_histogram_image(s);
    s.set_preview(1);
}

/// The Magenta channel view: its bar is highlighted.
fn scene_histogram_channel(s: &mut State) {
    scene_histogram_image(s);
    s.set_preview(5);
}

/// The Adjust tool: After / Before and the histogram atop the tool groups.
fn scene_histogram_editing(s: &mut State) {
    adjust_with(s, 1.45);
    s.view_size = VIEW;
    s.zoom_fit();
}

/// Zoomed in and panned: the navigator's rectangle shows the visible part.
fn scene_navigator(s: &mut State) {
    scene_polish_sheet(s);
    s.view_size = VIEW;
    s.zoom = 4.8;
    let it = &s.items[2];
    let c = [it.x_mm + it.w_mm * 0.6, it.y_mm + it.h_mm() * 0.45];
    s.center_view_on(c);
}

/// Headless: the sheet with the printer profile loaded (if it's present) and
/// the Color section open.
fn scene_color(s: &mut State) {
    s.color.load_printer(&scene_pmm());
    scene_sheet(s);
    s.set_preview(1);
    s.preview_folded = true;
    s.collapsed = [true, true, true, false, true, true];
}

/// Headless: the Color section with the reference chain (like Colorbox):
/// the package from `OPENDTF_PMM`, the CMYK reference from
/// `OPENDTF_REF_ICC` (neither is in the repo).
fn scene_color_reference(s: &mut State) {
    s.color.load_printer(&scene_pmm());
    if let Some(r) = std::env::var_os("OPENDTF_REF_ICC") {
        s.color.load_reference(std::path::Path::new(&r));
    }
    s.color.use_reference = true;
    scene_sheet(s);
    s.set_preview(1);
    s.preview_folded = true;
    s.collapsed = [true, true, true, false, true, true];
}

/// Headless: the Color section with a made-up printer profile and CMYK
/// reference loaded (synthetic profiles made in code, no vendor file; the
/// names and paths are invented), so Conversion, Reference and Variant show.
/// Only with the `demo-color` feature (screenshots).
#[cfg(feature = "demo-color")]
fn scene_color_made_up(s: &mut State) {
    use opendtf_rip::color::{IccProfile, PrinterProfile, ReferenceProfile, synthetic};
    let mut icc = IccProfile::from_bytes(synthetic::generic_cmyk_icc(), "My printer profile")
        .expect("synthetic profile");
    icc.name = "My printer profile".into();
    let mut p = PrinterProfile::from_parts(icc, None).expect("CMYK output");
    p.name = "My printer profile".into();
    p.path = "/Users/me/Profiles/My printer profile.pmm".into();
    s.color.printer = Some(std::sync::Arc::new(p));
    let mut r = IccProfile::from_bytes(synthetic::reference_cmyk_icc(), "Shop CMYK reference")
        .expect("synthetic reference");
    r.name = "Shop CMYK reference".into();
    if let Ok(mut r) = ReferenceProfile::from_icc(r) {
        r.path = "/Users/me/Profiles/Shop CMYK reference.icc".into();
        s.color.reference = Some(r);
    }
    s.color.use_reference = true;
    scene_sheet(s);
    s.set_preview(1);
    s.preview_folded = true;
    s.collapsed = [true, true, true, false, true, true];
}

/// Headless: the same sheet with the built-in conversion, for A/B.
fn scene_color_builtin(s: &mut State) {
    scene_sheet(s);
    s.set_preview(1);
    s.preview_folded = true;
    s.collapsed = [true, true, true, false, true, true];
}

/// Headless: [`scene_color_builtin`] with the original M1630 chosen (its
/// own built-in profile).
fn scene_color_builtin_original(s: &mut State) {
    s.prefs.prefs.printer_model = Some(opendtf_protocol::model::PrinterModel::Original);
    scene_color_builtin(s);
}

/// Headless: the night photo through the printer profile.
fn scene_photo_profile(s: &mut State) {
    s.color.load_printer(&scene_pmm());
    scene_photo(s);
}

// ── scroll story (opendtf.dev): sets of frames with identical framing ──

/// The tiger of the real order sheet framed alone (nothing selected), so
/// every frame of a set shows the same view. False without the scene art.
fn scroll_tiger(s: &mut State) -> bool {
    if !order_sheet(s, true) {
        return false;
    }
    // The canvas between the sheet list and the panels at 1440 × 900.
    s.view_size = [683.0, 620.0];
    // The nest note carries its run time: keep the frames identical.
    s.message = None;
    if let Some(stem) = scene_art("white")
        .first()
        .and_then(|p| p.file_stem())
        .and_then(|x| x.to_str())
        .map(str::to_string)
    {
        select_named(s, &stem);
        s.zoom_fit_selection();
        s.select(None);
    }
    s.preview_folded = false;
    true
}

/// Print the numbers a scroll scene shows (`OPENDTF_SCENE_DEBUG`).
fn scroll_report(s: &State, what: &str) {
    if std::env::var_os("OPENDTF_SCENE_DEBUG").is_none() {
        return;
    }
    let e = s.sheet_estimate();
    let tiger = s.items.iter().find(|it| it.name.contains("tiger"));
    eprintln!(
        "{what}: status “{}” · estimate ≈ {} (K C M Y W ml {:?}) · {:.2} m film · sheet {} · tiger ink {:?}",
        s.message.as_deref().unwrap_or("Ready"),
        crate::cost::fmt_ml(e.ink_total_ml()),
        e.ink_ml.map(|v| (v * 1000.0).round() / 1000.0),
        e.film_mm / 1000.0,
        s.fmt_len(s.length_mm()),
        tiger.and_then(|t| t.preview.as_ref()).map(|p| p.ink),
    );
}

/// Render-only: the tiger's real print job (the app's settings, 720 × 1440
/// dpi, halftoned) decoded per channel and averaged down to `out_h` rows of
/// ink coverage, written as `k c m y w .png` (ink dark on white) plus the
/// app's film-look composite of the same coverage, into `dir`.
fn dump_tiger_planes(s: &State, dir: &Path, out_h: u32) {
    let Some(it) = s.items.iter().find(|it| it.name.contains("tiger")) else {
        return;
    };
    let st = s.settings_for(it);
    let opt = render::job_options(&st, 720, 1440);
    let bytes = opendtf_rip::job::build_job(&it.image, &opt);
    let job = opendtf_protocol::job::Job::parse(&bytes).expect("the job parses");
    let (jw, rows) = (job.header.width_px, job.header.rows);
    // 720 × 1440 dpi: a device row is half as tall as a column is wide.
    let out_w = ((2 * jw as u64 * out_h as u64) / rows as u64).max(1) as u32;
    let n = (out_w * out_h) as usize;
    let mut sum = vec![[0f32; 5]; n];
    let mut count = vec![0u32; n];
    for y in 0..rows {
        let oy = (y as u64 * out_h as u64 / rows as u64) as usize;
        for x in 0..jw {
            let ox = (x as u64 * out_w as u64 / jw as u64) as usize;
            count[oy * out_w as usize + ox] += 1;
        }
        for c in 0..5 {
            let row = job.row(c, y);
            if row.iter().all(|&b| b == 0) {
                continue;
            }
            for x in 0..jw {
                let d = render::drop_weight(opendtf_protocol::job::pixel(row, x, 2));
                if d > 0.0 {
                    let ox = (x as u64 * out_w as u64 / jw as u64) as usize;
                    sum[oy * out_w as usize + ox][c as usize] += d;
                }
            }
        }
    }
    let cov: Vec<[f32; 5]> = sum
        .iter()
        .zip(&count)
        .map(|(s, &c)| s.map(|v| v / c.max(1) as f32))
        .collect();
    std::fs::create_dir_all(dir).expect("the planes folder");
    for (c, name) in ["k", "c", "m", "y", "w"].iter().enumerate() {
        let img = image::GrayImage::from_fn(out_w, out_h, |x, y| {
            let v = cov[(y * out_w + x) as usize][c].min(1.0);
            image::Luma([(255.0 * (1.0 - v)).round() as u8])
        });
        img.save(dir.join(format!("{name}.png")))
            .expect("save a plane");
    }
    let cells = render::ProofCells {
        w: out_w,
        h: out_h,
        cells: cov
            .iter()
            .map(|p| p.map(|v| 1.0 - (1.0 - v.min(1.0)).powf(render::DOT_GAIN)))
            .collect(),
        proof: None,
    };
    let film = render::composite(&cells, None);
    let flat = image::RgbImage::from_fn(out_w, out_h, |x, y| {
        let i = (y * out_w + x) as usize * 4;
        let a = film.data[i + 3] as f32 / 255.0;
        let bg = [38.0, 40.0, 48.0];
        image::Rgb(std::array::from_fn(|k| {
            (film.data[i + k] as f32 * a + bg[k] * (1.0 - a)).round() as u8
        }))
    });
    flat.save(dir.join("composite.png"))
        .expect("save the composite");
    let on_white = image::RgbImage::from_fn(out_w, out_h, |x, y| {
        let i = (y * out_w + x) as usize * 4;
        let a = film.data[i + 3] as f32 / 255.0;
        image::Rgb(std::array::from_fn(|k| {
            (film.data[i + k] as f32 * a + 255.0 * (1.0 - a)).round() as u8
        }))
    });
    on_white.save(dir.join("composite-on-white.png")).ok();
    if std::env::var_os("OPENDTF_SCENE_DEBUG").is_some() {
        let mean: Vec<f32> = (0..5)
            .map(|c| cov.iter().map(|p| p[c]).sum::<f32>() / n as f32 * 100.0)
            .collect();
        eprintln!(
            "planes: job {jw} × {rows} px at 720 × 1440 dpi, out {out_w} × {out_h}, white mode {:?}, mean coverage K C M Y W {mean:?} %",
            st.white_mode
        );
    }
}

/// The tiger in one Preview view (`PREVIEWS` index); with
/// `OPENDTF_PLANES_DIR` set, also its real job planes.
fn scroll_sep(s: &mut State, view: usize) {
    if !scroll_tiger(s) {
        return;
    }
    s.set_preview(view);
    render_all_now(s);
    if let Some(dir) = std::env::var_os("OPENDTF_PLANES_DIR") {
        dump_tiger_planes(s, Path::new(&dir), 1200);
    }
    scroll_report(s, "separations");
}

/// The tiger's white channel in white mode `mode` (`WHITE_MODES` index),
/// the White panel open.
fn scroll_underbase(s: &mut State, mode: usize) {
    s.print.white_mode = mode;
    if !scroll_tiger(s) {
        return;
    }
    s.collapsed = [true, true, false, true, true, true];
    s.set_preview(2);
    render_all_now(s);
    scroll_report(s, crate::WHITE_MODES[mode]);
}

/// The tiger knocked out for `shirt` and previewed on it (highlight off):
/// the same settings on every shirt.
fn scroll_knockout(s: &mut State, shirt: [u8; 3]) {
    knockout_on(s, Some(shirt));
    s.set_shirt(Some(shirt));
    s.set_look(crate::look::Look::Knockout);
    s.ko.no_highlight = true;
    s.message = None;
    render_all_now(s);
    scroll_report(s, "knockout");
}

/// The queue with Pause before each job on: the three jobs of the order,
/// the printer ready, 42 m of film left.
fn scroll_queue(s: &mut State) -> Vec<crate::queue::JobId> {
    let jobs = queue_jobs(s);
    s.message = None;
    s.usb = Some("M1630 Pro".into());
    s.link = device::Link::Ready;
    let ids = jobs.iter().map(|j| j.info.id).collect();
    for j in jobs {
        s.jobs.push(j);
    }
    s.jobs.pause_each = true;
    s.jobs.set_film_left(Some(42.0));
    s.jobs.ui.film_field.set_value(Some(42.0));
    s.jobs.ui.open = true;
    // "Start queue" releases the first job.
    s.jobs.start();
    ids
}

/// Job 1 printing (pass 34 of 120), Pause before each job on.
fn scene_scroll_queue_printing(s: &mut State) {
    let ids = scroll_queue(s);
    s.jobs.begin(ids[0], false);
    if let Some(a) = s.jobs.active.as_mut() {
        a.printing = true;
    }
    let (done, total) = (34, 120);
    let mut plan = print::Plan::example(total);
    plan.est_secs = s.jobs.jobs[0].info.est.secs;
    s.print_flow = PrintFlow::Printing {
        progress: print::Progress {
            done,
            total,
            last: format!("pass {done}/{total}: -> 2944 cols"),
            finished: None,
            ..Default::default()
        },
        plan,
    };
}

/// Job 1 printed; job 2 waits for "Start job" (Pause before each job).
fn scene_scroll_queue_waiting(s: &mut State) {
    let ids = scroll_queue(s);
    s.jobs.begin(ids[0], false);
    let (secs, film_mm) = (
        s.jobs.jobs[0].info.est.secs,
        s.jobs.jobs[0].info.film_m() * 1000.0,
    );
    s.jobs
        .end(crate::queue::Outcome::Printed, secs, film_mm, "");
    // The film job 1 used comes off the roll.
    s.jobs.ui.film_field.set_value(s.jobs.film_left_m);
}

/// Shelf packing ("before Auto-nest"), the sheet fitted.
fn scene_scroll_nest_before(s: &mut State) {
    crate::gang::scene_nest_before(s);
    scroll_report(s, "nest before");
}

/// The same sheet shape-nested, at the before frame's zoom and pan.
fn scene_scroll_nest_after(s: &mut State) {
    crate::gang::scene_nest_before(s);
    let (zoom, pan) = (s.zoom, s.pan);
    s.message = None;
    s.gang.mode = crate::gang::Mode::Shapes;
    s.gang.turns = if scene_art("gang-sheet").is_empty() {
        crate::gang::Turns::Any
    } else {
        crate::gang::Turns::None
    };
    s.nest_now();
    render_all_now(s);
    (s.zoom, s.pan) = (zoom, pan);
    scroll_report(s, "nest after");
}

/// The white choke test's print confirmation (the strip prepared through the
/// RIP with the sheet's white settings).
fn scene_choke_confirm(s: &mut State) {
    scene_sheet(s);
    s.usb = Some("M1630 Pro".into());
    s.link = device::Link::Ready;
    let job = crate::choke::choke_job(
        s.print.inflate_px,
        s.choke_settings(),
        s.roll_mm,
        s.print.mirror,
        s.print.margin_mm,
        s.job_weave(),
    );
    if let Ok(mut p) = job.prepare(s.print.auto_cut, 0.0) {
        p.plan.choke_test = Some(s.print.inflate_px);
        s.print_flow = crate::PrintFlow::Confirm(Box::new(p));
    }
}

/// "Which block has the cleanest edges?" with Choke 3 picked.
fn scene_choke_pick(s: &mut State) {
    scene_sheet(s);
    s.choke_printed(0);
    s.choke_choose(-3);
}

/// "Which printer is this?": a printer just connected, M1630 picked.
fn scene_model_ask(s: &mut State) {
    scene_sheet(s);
    s.usb = Some(crate::device::SERIES_NAME.into());
    s.link = device::Link::NeedModel;
    s.prefs.prefs.printer_model = None;
    s.model_choose(crate::printer_model::Pick::Model(
        opendtf_protocol::model::PrinterModel::Original,
    ));
}
