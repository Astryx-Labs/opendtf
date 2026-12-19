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

    #[test]
    fn system_follows_the_os() {
        assert!(Theme::System.is_dark(true));
        assert!(!Theme::System.is_dark(false));
        assert!(Theme::Dark.is_dark(false));
        assert!(!Theme::Light.is_dark(true));
    }
}
