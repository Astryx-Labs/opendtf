//! Light and dark chrome.
//!
//! The views name their chrome colors with hex tokens of the dark palette
//! (`c(0x17191e)`, `bg_panel()`, …). Every color goes through
//! [`crate::view::c`], which asks [`map`] for the token's light-theme value
//! while the light theme is on; colors that aren't chrome tokens (inks,
//! artwork, the film the sheet is drawn on, white handles) pass through
//! unchanged. So a new view keeps working in both themes as long as it uses
//! the palette's tokens, and the two palettes live side by side here.
//!
//! The canvas around the sheet stays a neutral gray in both themes (dark
//! gray in dark, mid gray in light): artwork colors are judged against it.

use std::cell::Cell;

use serde::{Deserialize, Serialize};

/// The user's theme choice (Preferences → Appearance).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Dark,
    Light,
    /// Follow the system's appearance.
    System,
}

impl Theme {
    pub const ALL: [Theme; 3] = [Theme::Dark, Theme::Light, Theme::System];

    pub fn name(self) -> &'static str {
        match self {
            Theme::Dark => "Dark",
            Theme::Light => "Light",
            Theme::System => "System",
        }
    }

    /// Dark chrome? `system_dark`: the system's appearance.
    pub fn is_dark(self, system_dark: bool) -> bool {
        match self {
            Theme::Dark => true,
            Theme::Light => false,
            Theme::System => system_dark,
        }
    }

    /// The native appearance (title bar, menus, dialogs) to ask for.
    pub fn scheme(self) -> rune::ColorScheme {
        match self {
            Theme::Dark => rune::ColorScheme::Dark,
            Theme::Light => rune::ColorScheme::Light,
            Theme::System => rune::ColorScheme::System,
        }
    }
}

thread_local! {
    /// The chrome the current view run draws (set at the top of `view`).
    static DARK: Cell<bool> = const { Cell::new(true) };
}

pub fn set_dark(dark: bool) {
    DARK.with(|d| d.set(dark));
}

pub fn dark() -> bool {
    DARK.with(Cell::get)
}

/// Dark palette token → its light-theme value. Each pair is tuned for the
/// same role: surfaces get lighter in the same order, text and status
/// colors darken until they keep WCAG AA contrast on the light panels.
pub const LIGHT: &[(u32, u32)] = &[
    // Surfaces.
    (0x121419, 0xe8eaee), // app background, toolbar wells
    (0x17191e, 0xf7f8fa), // panels
    (0x101216, 0xe4e6ea), // ruler band
    (0x1d2027, 0xeceef2), // chips, raised rows
    (0x20242c, 0xeef0f4), // row hover
    (0x23272f, 0xe3e6eb), // hover
    (0x2f333c, 0xdfe2e7), // placeholders, tracks
    (0x343a45, 0xcfd4dc), // pressed hover
    (0x2e333d, 0xd3d7de), // separators
    (0x1c1f26, 0xdde0e5), // grid lines
    (0x22262e, 0xbcc0c7), // curve-graph grid
    // Canvas: neutral gray around the sheet in both themes.
    (0x0f1115, 0xa9abaf),
    // Lines and borders.
    (0x262a33, 0xd5d8de),
    (0x2a2e37, 0xd0d4da),
    (0x3a3f4a, 0xb9bec7),
    (0x4a505c, 0xa3a9b3),
    (0xd9dce1, 0xffffff), // slider knobs
    // Selection.
    (0x23304a, 0xdce7fc),
    (0x283754, 0xcfdefa),
    (0x4c8dff, 0x2563d8),
    (0x7fa8ff, 0x1f5bcc),
    (0x9b7bff, 0x6447d0),
    // Text.
    (0xe6e8ec, 0x1b1e24),
    (0x9aa1ad, 0x555c69),
    (0x8a92a0, 0x585f6b),
    (0x8a93a6, 0x5a6273),
    (0x5d636e, 0x8d939d),
    // Status.
    (0xe5b94e, 0x8a5a00), // warning amber
    (0xe5a03c, 0x9a5800),
    (0xf06b6b, 0xc0262d), // error red
    (0xff8a7a, 0xb8322a),
    (0x4cc38a, 0x0f7344), // ok green
    // Error banner.
    (0x3a1d22, 0xfde9ea),
    (0x7a2e37, 0xefb5b9),
    (0xffb4b4, 0x8e1c22),
    // Queue | History panel and the print / control bar.
    (0x161920, 0xeceef2), // queue panel
    (0x1b1f27, 0xf9fafb), // queue cards
    (0x2c313b, 0xd9dce2), // card borders
    (0x262b35, 0xe6e9ee), // bar groups, neutral tags, row hover
    (0x2f3540, 0xdce0e6), // bar group hover
    (0x343b48, 0xd3d8df), // remove-button hover
    (0x3a404c, 0xc3c8d0), // outlines, bar separators
    (0x33373f, 0xc6cad1), // disabled grip
    (0x0e1013, 0xe1e4e9), // progress track
    (0x3a4252, 0xc9d0db), // jog arrow pressed
    (0x303644, 0xd5dae2), // jog arrow hover
    (0x15171c, 0xeceef2), // code wells
    (0xc9cdd4, 0x3a404b), // secondary labels
    (0x8a919d, 0x5c636f), // group labels, shortcuts
    (0x5aa9ff, 0x1f5bcc), // links, progress
    (0x3ecf8e, 0x0f7344), // done check
    // Print sheet: light on dark chrome, dark on light chrome.
    (0xf2f3f5, 0x1d2129), // Print sheet fill
    (0xfafbfc, 0x2c313a), // Print sheet hover
    (0xdadde2, 0x2b2f37), // ▾ fill
    (0xeceef1, 0x373c46), // ▾ hover
    (0xb9bdc4, 0x4a505b), // the line between them
    (0x111317, 0xffffff), // their ink
    (0x343944, 0xd3d7de), // ▾ disabled
    // Status fills, borders and ink: blue (printing, waiting).
    (0x1f3350, 0xdde9fb),
    (0xcfe4ff, 0x1b4f9c),
    (0x1b2433, 0xeef4fe),
    (0x2f4a70, 0xa9c5ee),
    (0x1d2a3a, 0xe8f0fc),
    (0x2e4a7a, 0xa9c5ee),
    (0xb4d0ff, 0x1b4f9c),
    // Amber (paused, waiting for you, film, preflight issues).
    (0x3a3220, 0xfaf0d7),
    (0x463c26, 0xf3e3b8),
    (0xf3d68a, 0x7a5200),
    (0x2a2618, 0xfdf6e3),
    (0x5a4e2a, 0xe3cf94),
    (0xd8c48e, 0x6b5310),
    (0x2a2416, 0xfdf6e3),
    (0x5c4a1f, 0xe3cf94),
    // Red (stopped, errors).
    (0x3a2626, 0xfde8e6),
    (0x5a3434, 0xf0bdb6),
    (0x2a1f22, 0xfdf1f0),
    (0x4a2a2a, 0xfbdcd8),
    (0x4a2e2e, 0xf8d7d2),
    (0x7a4a44, 0xd99a92),
    (0xffd2cb, 0x9b2c22),
    (0xffb3a8, 0x9b2c22),
    (0xe9b8b0, 0x7d3a33),
    (0xc9b0ad, 0x8a3d36),
    // Green (preflight ready).
    (0x1f3328, 0xe1f3e8),
    (0x26402f, 0xd0ecdb),
    // The compare's Before badge ink (on the amber badge, dark amber in light).
    (0x1a1406, 0xffffff),
];

/// Colors views may use that are not chrome and look the same in both
/// themes: process inks, the film, black shadows and scrims.
#[cfg(test)]
pub const PASS_THROUGH: &[u32] = &[
    0x1a1a1e, // black ink
    0x2a2a30, // black ink (ink-use rows)
    0x2a2d34, // the film
    0x000000, // shadows, scrims (with alpha)
];

/// The color to draw for a palette token (or any other color) right now.
pub fn map(hex: u32) -> u32 {
    if dark() {
        return hex;
    }
    LIGHT
        .iter()
        .find(|(d, _)| *d == hex)
        .map_or(hex, |(_, l)| *l)
}

/// WCAG 2 relative luminance of an sRGB hex color.
#[cfg(test)]
pub fn luminance(hex: u32) -> f64 {
    let ch = |v: u32| {
        let c = v as f64 / 255.0;
        if c <= 0.039_28 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * ch((hex >> 16) & 0xff) + 0.7152 * ch((hex >> 8) & 0xff) + 0.0722 * ch(hex & 0xff)
}

/// WCAG 2 contrast ratio between two colors (1 … 21).
#[cfg(test)]
pub fn contrast(a: u32, b: u32) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Body text, secondary text and status colors on every surface text
    /// sits on, in both themes.
    #[test]
    fn text_meets_wcag_aa_on_panels_in_both_themes() {
        const PANELS: [u32; 3] = [0x17191e, 0x121419, 0x1d2027];
        const TEXT: [u32; 2] = [0xe6e8ec, 0x9aa1ad];
        const STATUS: [u32; 3] = [0xe5b94e, 0xf06b6b, 0x4cc38a];
        for dark_theme in [true, false] {
            set_dark(dark_theme);
            for bg in PANELS {
                for fg in TEXT.iter().chain(&STATUS) {
                    let r = contrast(map(*fg), map(bg));
                    assert!(
                        r >= 4.5,
                        "{fg:06x} on {bg:06x} (dark {dark_theme}): {r:.2} < 4.5"
                    );
                }
            }
            // The error banner's text on its own fill.
            let r = contrast(map(0xffb4b4), map(0x3a1d22));
            assert!(r >= 4.5, "banner (dark {dark_theme}): {r:.2}");
        }
        set_dark(true);
    }

    #[test]
    fn light_theme_remaps_chrome_but_not_inks() {
        set_dark(false);
        assert_eq!(map(0x17191e), 0xf7f8fa);
        // Process inks, white handles and the film pass through.
        for ink in [0x00a8e6, 0xe0008c, 0xf9d600, 0x1a1a1e, 0xffffff, 0x2a2d34] {
            assert_eq!(map(ink), ink);
        }
        set_dark(true);
        assert_eq!(map(0x17191e), 0x17191e);
    }

    #[test]
    fn every_token_is_listed_once() {
        for (i, (d, _)) in LIGHT.iter().enumerate() {
            assert!(
                LIGHT[i + 1..].iter().all(|(o, _)| o != d),
                "{d:06x} listed twice"
            );
        }
    }

    #[test]
    fn canvas_stays_neutral_gray() {
        for dark_theme in [true, false] {
            set_dark(dark_theme);
            let g = map(0x0f1115);
            let (r, gg, b) = ((g >> 16) & 0xff, (g >> 8) & 0xff, g & 0xff);
            // Neutral: channels within a few levels of each other.
            assert!(r.abs_diff(b) <= 8 && gg.abs_diff(b) <= 8, "{g:06x}");
            // Gray, not white: well away from the panels.
            assert!(luminance(g) < 0.5, "{g:06x}");
        }
        set_dark(true);
    }

    /// Every `0xRRGGBB` literal in a view's source, with its line.
    fn literals(src: &str) -> Vec<(u32, usize)> {
        let b = src.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i + 8 <= b.len() {
            let hex = &b[i + 2..i + 8];
            let word_end = b.get(i + 8).is_none_or(|c| !c.is_ascii_alphanumeric());
            let word_start = i == 0 || !b[i - 1].is_ascii_alphanumeric();
            if b[i] == b'0'
                && b[i + 1] == b'x'
                && word_start
                && word_end
                && hex.iter().all(u8::is_ascii_hexdigit)
            {
                let v = u32::from_str_radix(std::str::from_utf8(hex).unwrap(), 16).unwrap();
                out.push((v, src[..i].matches('\n').count() + 1));
                i += 8;
            } else {
                i += 1;
            }
        }
        out
    }

    const VIEWS: [(&str, &str); 15] = [
        ("view.rs", include_str!("view.rs")),
        ("view_picker.rs", include_str!("view_picker.rs")),
        ("view_escp.rs", include_str!("view_escp.rs")),
        ("view_queue.rs", include_str!("view_queue.rs")),
        ("view_edit.rs", include_str!("view_edit.rs")),
        ("view_gang.rs", include_str!("view_gang.rs")),
        ("view_kit.rs", include_str!("view_kit.rs")),
        ("view_halftone.rs", include_str!("view_halftone.rs")),
        ("view_lpi.rs", include_str!("view_lpi.rs")),
        ("view_options.rs", include_str!("view_options.rs")),
        ("view_prefs.rs", include_str!("view_prefs.rs")),
        ("view_preview.rs", include_str!("view_preview.rs")),
        ("view_project.rs", include_str!("view_project.rs")),
        ("view_tools.rs", include_str!("view_tools.rs")),
        ("view_update.rs", include_str!("view_update.rs")),
    ];

    fn mapped(v: u32) -> bool {
        LIGHT.iter().any(|(d, _)| *d == v) || PASS_THROUGH.contains(&v)
    }

    /// A dark color written into a view must have a light-theme value (or
    /// be a deliberate pass-through: inks, the film, shadows). Otherwise
    /// it shows up as a dark patch on the light theme.
    #[test]
    fn views_use_no_dark_color_missing_from_the_light_map() {
        let mut bad = Vec::new();
        for (file, src) in VIEWS {
            for (v, line) in literals(src) {
                if luminance(v) < 0.08 && !mapped(v) {
                    bad.push(format!("{file}:{line}: {v:06x}"));
                }
            }
        }
        assert!(
            bad.is_empty(),
            "dark colors with no light value:\n{}",
            bad.join("\n")
        );
    }

    /// The queue panel maps every color it names (light ones too: its
    /// status text would be unreadable on the light panels).
    #[test]
    fn queue_panel_maps_every_color() {
        let bad: Vec<String> = literals(include_str!("view_queue.rs"))
            .into_iter()
            .filter(|(v, _)| !mapped(*v))
            .map(|(v, line)| format!("view_queue.rs:{line}: {v:06x}"))
            .collect();
        assert!(bad.is_empty(), "unmapped:\n{}", bad.join("\n"));
    }

    #[test]
    fn the_literal_scanner_finds_colors_only() {
        let src = "c(0x1b1f27)\nlet x = 0x10; c(0xABCDEF) 0x1234567";
        assert_eq!(literals(src), vec![(0x1b1f27, 1), (0xabcdef, 2)]);
    }

    /// Status chips, tags, banners and the Print button stay readable in
    /// both themes.
    #[test]
    fn queue_and_bar_ink_meets_aa_in_both_themes() {
        for dark_theme in [true, false] {
            set_dark(dark_theme);
            for (fill, ink) in [
                (0x3a2626, 0xffd2cb),
                (0x1f3350, 0xcfe4ff),
                (0x3a3220, 0xf3d68a),
                (0x4a2a2a, 0xffb3a8),
                (0x262b35, 0xc9cdd4),
                (0x262b35, 0x9aa1ad),
                (0x1b2433, 0xcfe4ff),
                (0x2a2618, 0xf3d68a),
                (0x2a2618, 0xd8c48e),
                (0xf2f3f5, 0x111317),
                (0xdadde2, 0x111317),
                (0x1d2a3a, 0xb4d0ff),
                (0x463c26, 0xf3d68a),
                (0xe5b94e, 0x1a1406),
            ] {
                let r = contrast(map(ink), map(fill));
                assert!(
                    r >= 4.5,
                    "{ink:06x} on {fill:06x} (dark {dark_theme}): {r:.2}"
                );
            }
        }
        set_dark(true);
    }

    #[test]
    fn system_follows_the_os() {
        assert!(Theme::System.is_dark(true));
        assert!(!Theme::System.is_dark(false));
        assert!(Theme::Dark.is_dark(false));
        assert!(!Theme::Light.is_dark(true));
    }
}
