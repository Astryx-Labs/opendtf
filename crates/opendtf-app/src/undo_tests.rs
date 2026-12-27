//! Undo / redo of the sheet's settings (white, ink, media, color, output,
//! garment preview): named steps, coalescing, and restoring.

use std::time::{Duration, Instant};

use opendtf_protocol::pass::PrintSpeed;
use opendtf_protocol::weave::{PrintDirection, WeaveStep, WhiteVolume};
use opendtf_rip::color::Intent;

use crate::media::CUSTOM_ROLL;
use crate::{Item, State};

type Change = fn(&mut State);

/// Every settings group the inspector and the Print dialog change, and the
/// step's name in the Edit menu.
const GROUPS: &[(&str, Change)] = &[
    ("White mode", |s| s.set_print(|p| p.white_mode = 3)),
    ("White underbase", |s| s.set_print(|p| p.white_off = true)),
    ("White inflation", |s| s.set_print(|p| p.inflate_px = 12)),
    ("Less white under darks", |s| {
        s.set_print(|p| p.dark_reduce = 0.4)
    }),
    ("White volume", |s| {
        s.set_print(|p| p.white_volume = WhiteVolume::Double)
    }),
    ("Halftone white", |s| {
        s.set_print(|p| p.white_screen = Some(Default::default()))
    }),
    ("Ink volume", |s| {
        s.set_print(|p| p.ink_volume = [5, 0, -5, 10])
    }),
    ("Ink cap", |s| s.set_print(|p| p.dot_max = 0.5)),
    ("Drop sizes", |s| s.set_print(|p| p.large_drops = false)),
    ("Mirror", |s| s.set_print(|p| p.mirror = !p.mirror)),
    ("Feathering", |s| {
        s.set_print(|p| p.feather = WeaveStep::Fine)
    }),
    ("Print direction", |s| {
        s.set_print(|p| p.direction = PrintDirection::Unidirectional)
    }),
    ("Print speed", |s| {
        s.set_print(|p| p.speed = PrintSpeed::Low)
    }),
    ("Auto cut", |s| s.set_print(|p| p.auto_cut = true)),
    ("Start margin", |s| s.set_print(|p| p.margin_mm = 80.0)),
    ("Garment color", |s| s.set_garment(Some([20, 20, 22]))),
    ("Media", |s| {
        s.set_media(|m| {
            m.roll_preset = CUSTOM_ROLL;
            m.roll_custom_mm = 400.0;
        })
    }),
    ("Gap", |s| {
        s.spacing_mm = 9.0;
        s.sheet_changed();
    }),
    ("Color management", |s| {
        s.set_color(|c| c.intent = Intent::Saturation)
    }),
];

#[test]
fn every_settings_group_is_one_named_undo_step() {
    for (name, change) in GROUPS {
        let mut s = State::default();
        let before = s.sheet_now();
        change(&mut s);
        let after = s.sheet_now();
        assert_ne!(before, after, "{name}: changed nothing");
        assert_eq!(s.undo_title(), format!("Undo {name}"));
        assert!(s.undo(), "{name}");
        assert_eq!(s.sheet_now(), before, "{name}: undo restores");
        assert_eq!(s.redo_title(), format!("Redo {name}"));
        assert!(!s.can_undo(), "{name}: one step");
        assert!(s.redo(), "{name}");
        assert_eq!(s.sheet_now(), after, "{name}: redo reapplies");
        assert_eq!(s.undo_title(), format!("Undo {name}"));
    }
}

#[test]
fn the_edit_menu_names_the_step() {
    let mut s = State::default();
    s.set_print(|p| p.white_mode = 2);
    let titles: Vec<String> = crate::menus::items(&s, false)
        .iter()
        .map(|i| i.title().to_string())
        .collect();
    assert!(titles.iter().any(|t| t == "Undo White mode"), "{titles:?}");
    s.undo();
    let titles: Vec<String> = crate::menus::items(&s, false)
        .iter()
        .map(|i| i.title().to_string())
        .collect();
    assert!(titles.iter().any(|t| t == "Redo White mode"));
    assert_eq!(s.message.as_deref(), Some("Undone: White mode."));
}

#[test]
fn unchanged_settings_make_no_step() {
    let mut s = State::default();
    s.set_print(|_| {});
    s.set_print(|p| p.white_mode = 0);
    assert!(!s.can_undo());
    assert_eq!(s.undo_title(), "Undo");
}

#[test]
fn a_slider_drag_is_one_step() {
    let mut s = State::default();
    // Live steps change the setting in place; release applies it.
    for v in [2, 6, 10, 14] {
        s.print.inflate_px = v;
    }
    s.set_print(|p| p.inflate_px = 18);
    // A slider that applies as it moves: coalesced by name and time.
    for m in [100.0, 95.0, 90.0, 85.0] {
        s.set_print(|p| p.margin_mm = m);
    }
    assert_eq!(s.undo.len(), 2);
    assert!(s.undo());
    assert_eq!(s.print.margin_mm, 105.0);
    assert_eq!(s.print.inflate_px, 18);
    assert!(s.undo());
    assert_eq!(s.print.inflate_px, 0);
}

#[test]
fn coalescing_ends_with_time_another_setting_or_a_break() {
    let mut s = State::default();
    s.set_print(|p| p.margin_mm = 100.0);
    s.sheet_break();
    s.set_print(|p| p.margin_mm = 90.0);
    assert_eq!(s.undo.len(), 2, "a break ends the step");
    s.set_print(|p| p.mirror = false);
    s.set_print(|p| p.margin_mm = 80.0);
    assert_eq!(s.undo.len(), 4, "another setting in between");
    // Long after the last change: a new step.
    if let Some((_, t)) = s.last_sheet.as_mut() {
        *t = Instant::now() - Duration::from_secs(5);
    }
    s.set_print(|p| p.margin_mm = 70.0);
    assert_eq!(s.undo.len(), 5);
    // Toggled and back within the window: no step at all.
    let mut t = State::default();
    t.set_print(|p| p.mirror = false);
    t.set_print(|p| p.mirror = true);
    assert!(!t.can_undo());
}

#[test]
fn a_batch_is_one_named_step() {
    let mut s = State::default();
    let before = s.sheet_now();
    s.sheet_batch("Apply preset", |s| {
        s.set_print(|p| {
            p.white_mode = 2;
            p.speed = PrintSpeed::Medium;
        });
        s.set_color(|c| c.bpc = !c.bpc);
    });
    assert_eq!(s.undo.len(), 1);
    assert_eq!(s.undo_title(), "Undo Apply preset");
    s.undo();
    assert_eq!(s.sheet_now(), before);
}

#[test]
fn undo_of_a_narrower_media_puts_items_back() {
    let mut s = State::default();
    let mut it = Item::new("a", image::RgbaImage::new(10, 10), 100.0);
    it.x_mm = 300.0;
    s.items.push(it);
    s.set_media(|m| {
        m.roll_preset = CUSTOM_ROLL;
        m.roll_custom_mm = 200.0;
    });
    assert!(s.items[0].x_mm <= 100.0, "clamped inside the new width");
    assert!(s.undo());
    assert_eq!(s.items[0].x_mm, 300.0);
    assert_eq!(s.media, crate::media::Media::default());
}

#[test]
fn settings_and_item_steps_interleave() {
    let mut s = State::default();
    s.items
        .push(Item::new("a", image::RgbaImage::new(10, 10), 50.0));
    s.select(Some(0));
    s.set_print(|p| p.white_mode = 1);
    // A live change in place, then an item edit: the change gets its own step.
    s.print.dark_reduce = 0.5;
    s.checkpoint_as("Move");
    s.items[0].x_mm = 40.0;
    assert_eq!(s.undo_title(), "Undo Move");
    s.undo();
    assert_eq!(s.items[0].x_mm, 0.0);
    assert_eq!(s.print.dark_reduce, 0.5);
    assert_eq!(s.undo_title(), "Undo Less white under darks");
    s.undo();
    assert_eq!(s.print.dark_reduce, 0.0);
    assert_eq!(s.print.white_mode, 1);
    s.undo();
    assert_eq!(s.print.white_mode, 0);
    assert!(!s.can_undo());
}

#[test]
fn loading_starts_a_fresh_history() {
    let mut s = State::default();
    s.set_print(|p| p.white_mode = 1);
    s.settle_sheet();
    assert!(!s.can_undo());
    // The settled settings are the base: the next change undoes to them.
    s.set_print(|p| p.white_mode = 2);
    s.undo();
    assert_eq!(s.print.white_mode, 1);
}
