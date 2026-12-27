//! Paper sizes for printers driven through the computer's own printer driver
//! (the "system" backend: any printer on this computer).
//!
//! Sizes are in inches, portrait (width ≤ height). Names are the ones CUPS
//! and most printer drivers know (`Letter`, `A4`, …), so the same name can go
//! straight into `lp -o media=`.

/// A paper size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Paper {
    Letter,
    Legal,
    /// 11 × 17 in.
    Tabloid,
    /// 13 × 19 in (often called Super B).
    Super13x19,
    A4,
    A3,
    /// 329 × 483 mm.
    A3Plus,
    /// Any width × height, inches.
    Custom {
        w_in: f32,
        h_in: f32,
    },
}

impl Paper {
    /// The presets, in the order they're offered.
    pub const PRESETS: [Paper; 7] = [
        Paper::Letter,
        Paper::Legal,
        Paper::Tabloid,
        Paper::Super13x19,
        Paper::A4,
        Paper::A3,
        Paper::A3Plus,
    ];

    /// Width and height, inches.
    pub fn size_in(self) -> (f32, f32) {
        const MM: f32 = 1.0 / 25.4;
        match self {
            Paper::Letter => (8.5, 11.0),
            Paper::Legal => (8.5, 14.0),
            Paper::Tabloid => (11.0, 17.0),
            Paper::Super13x19 => (13.0, 19.0),
            Paper::A4 => (210.0 * MM, 297.0 * MM),
            Paper::A3 => (297.0 * MM, 420.0 * MM),
            Paper::A3Plus => (329.0 * MM, 483.0 * MM),
            Paper::Custom { w_in, h_in } => (w_in, h_in),
        }
    }

    /// Width and height in PDF points (1/72 in).
    pub fn size_pt(self) -> (f32, f32) {
        let (w, h) = self.size_in();
        (w * 72.0, h * 72.0)
    }

    /// The short name used in profiles and on the command line.
    pub fn key(self) -> String {
        match self {
            Paper::Letter => "letter".into(),
            Paper::Legal => "legal".into(),
            Paper::Tabloid => "tabloid".into(),
            Paper::Super13x19 => "13x19".into(),
            Paper::A4 => "a4".into(),
            Paper::A3 => "a3".into(),
            Paper::A3Plus => "a3plus".into(),
            Paper::Custom { w_in, h_in } => format!("{}x{}in", trim(w_in), trim(h_in)),
        }
    }

    /// The name shown to people.
    pub fn label(self) -> String {
        match self {
            Paper::Letter => "Letter (8.5 × 11 in)".into(),
            Paper::Legal => "Legal (8.5 × 14 in)".into(),
            Paper::Tabloid => "Tabloid (11 × 17 in)".into(),
            Paper::Super13x19 => "13 × 19 in".into(),
            Paper::A4 => "A4 (210 × 297 mm)".into(),
            Paper::A3 => "A3 (297 × 420 mm)".into(),
            Paper::A3Plus => "A3+ (329 × 483 mm)".into(),
            Paper::Custom { w_in, h_in } => format!("{} × {} in", trim(w_in), trim(h_in)),
        }
    }

    /// The `media=` value for CUPS (`lp -o media=…`): the standard names
    /// drivers know, or `Custom.WxHin`.
    pub fn cups_media(self) -> String {
        match self {
            Paper::Letter => "Letter".into(),
            Paper::Legal => "Legal".into(),
            Paper::Tabloid => "Tabloid".into(),
            Paper::A4 => "A4".into(),
            Paper::A3 => "A3".into(),
            p => {
                let (w, h) = p.size_in();
                format!("Custom.{}x{}in", trim(w), trim(h))
            }
        }
    }

    /// Parse a key: a preset name (`letter`, `a4`, `13x19`, `a3plus`, also
    /// `a3+`) or a custom size `WxH` / `WxHin` in inches or `WxHmm`.
    pub fn parse(s: &str) -> Option<Paper> {
        let k = s.trim().to_ascii_lowercase();
        let preset = match k.as_str() {
            "letter" => Some(Paper::Letter),
            "legal" => Some(Paper::Legal),
            "tabloid" | "11x17" | "11x17in" => Some(Paper::Tabloid),
            "13x19" | "13x19in" | "superb" | "super-b" => Some(Paper::Super13x19),
            "a4" => Some(Paper::A4),
            "a3" => Some(Paper::A3),
            "a3plus" | "a3+" => Some(Paper::A3Plus),
            _ => None,
        };
        if preset.is_some() {
            return preset;
        }
        let (body, scale) = if let Some(b) = k.strip_suffix("mm") {
            (b, 1.0 / 25.4)
        } else if let Some(b) = k.strip_suffix("in") {
            (b, 1.0)
        } else {
            (k.as_str(), 1.0)
        };
        let (w, h) = body.split_once('x')?;
        let w: f32 = w.trim().parse().ok()?;
        let h: f32 = h.trim().parse().ok()?;
        let (w, h) = (w * scale, h * scale);
        (w.is_finite() && h.is_finite() && (1.0..=60.0).contains(&w) && (1.0..=240.0).contains(&h))
            .then_some(Paper::Custom { w_in: w, h_in: h })
    }
}

/// `8.5`, `13`, `11.69`: up to two decimals, no trailing zeros.
fn trim(v: f32) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_have_exact_sizes_in_points() {
        assert_eq!(Paper::Letter.size_pt(), (612.0, 792.0));
        assert_eq!(Paper::Tabloid.size_pt(), (792.0, 1224.0));
        assert_eq!(Paper::Super13x19.size_pt(), (936.0, 1368.0));
        let (w, h) = Paper::A4.size_pt();
        assert!(
            (w - 595.276).abs() < 0.01 && (h - 841.89).abs() < 0.01,
            "{w} {h}"
        );
    }

    #[test]
    fn keys_parse_back_and_custom_sizes_read() {
        for p in Paper::PRESETS {
            assert_eq!(Paper::parse(&p.key()), Some(p), "{}", p.key());
        }
        assert_eq!(Paper::parse("A3+"), Some(Paper::A3Plus));
        assert_eq!(
            Paper::parse("8x10"),
            Some(Paper::Custom {
                w_in: 8.0,
                h_in: 10.0
            })
        );
        let Some(Paper::Custom { w_in, .. }) = Paper::parse("254x300mm") else {
            panic!("mm")
        };
        assert!((w_in - 10.0).abs() < 1e-4);
        assert_eq!(Paper::parse("0x5"), None);
        assert_eq!(Paper::parse("banana"), None);
    }

    #[test]
    fn cups_names_use_standard_media_or_custom() {
        assert_eq!(Paper::Letter.cups_media(), "Letter");
        assert_eq!(Paper::Super13x19.cups_media(), "Custom.13x19in");
        assert_eq!(
            Paper::Custom {
                w_in: 8.0,
                h_in: 10.5
            }
            .cups_media(),
            "Custom.8x10.5in"
        );
    }
}
