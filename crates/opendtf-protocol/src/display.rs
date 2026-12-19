//! The printer's front-panel display is driven by the host.
//!
//! Vendor control request `0xEC` (OUT, wIndex = wLength = 26) carries one
//! 16-character line: `57 4C 1A 20 80 00 <line> 00 10` + 16 ASCII bytes +
//! a check byte = sum of the first 25 bytes (64/64 distinct frames in
//! capture 005). Without a host writing it, the panel shows "Offline Mode".

/// Setup packet for one display line (bmRequestType 0x40, bRequest 0xEC).
pub const LINE_SETUP: [u8; 8] = [0x40, 0xEC, 0x00, 0x00, 0x1A, 0x00, 0x1A, 0x00];
/// The read the vendor issues after each line (bRequest 0xED, 17 bytes).
pub const ACK_SETUP: [u8; 8] = [0xC0, 0xED, 0x1E, 0x00, 0x00, 0x10, 0x11, 0x00];

/// 16-byte panel session frame `57 4C 10 20 <v> 00…` + check byte. The host
/// sends v = 0x3C once when it connects, then v = 0x00 every few seconds.
pub fn session_frame(v: u8) -> [u8; 16] {
    let mut f = [0u8; 16];
    f[..5].copy_from_slice(&[0x57, 0x4C, 0x10, 0x20, v]);
    f[15] = f[..15].iter().fold(0u8, |a, b| a.wrapping_add(*b));
    f
}
pub const SESSION_SETUP: [u8; 8] = [0x40, 0xEC, 0x00, 0x00, 0x10, 0x00, 0x10, 0x00];
/// 8-byte frame the host sends once, between the two session frames
/// (constant in capture 005).
pub const HELLO: [u8; 8] = [0x59, 0x4C, 0x57, 0x01, 0x08, 0xE9, 0x00, 0xEE];
pub const HELLO_SETUP: [u8; 8] = [0x40, 0xEC, 0x00, 0x00, 0x08, 0x00, 0x08, 0x00];

/// Frame for `line` (0..=3). Text is padded/truncated to 16 characters;
/// non-ASCII becomes '?'.
pub fn line_frame(line: u8, text: &str) -> [u8; 26] {
    let mut f = [0u8; 26];
    f[..9].copy_from_slice(&[0x57, 0x4C, 0x1A, 0x20, 0x80, 0x00, line & 3, 0x00, 0x10]);
    let mut chars = text.chars().map(|c| {
        if c.is_ascii() && !c.is_ascii_control() {
            c as u8
        } else {
            b'?'
        }
    });
    for b in &mut f[9..25] {
        *b = chars.next().unwrap_or(b' ');
    }
    f[25] = f[..25].iter().fold(0u8, |a, b| a.wrapping_add(*b));
    f
}

/// Centre `text` in 16 columns (the vendor centres its status words).
pub fn centred(text: &str) -> String {
    let t: String = text.chars().take(16).collect();
    let pad = (16 - t.chars().count()) / 2;
    format!("{}{t}", " ".repeat(pad))
}

/// Right-align `text` in 16 columns.
pub fn right(text: &str) -> String {
    let t: String = text.chars().take(16).collect();
    format!("{t:>16}")
}

/// A bottom line with soft-key labels: `left` (RETURN) left-aligned,
/// `right` (ENTER) right-aligned, in 16 columns.
pub fn soft_labels(left: &str, right: &str) -> String {
    let l: String = left.chars().take(16).collect();
    let room = 16 - l.chars().count();
    let r: String = right.chars().take(room).collect();
    format!("{l}{r:>room$}")
}

/// Colorbox's idle "ready" screen: "Ready" centred, the print start margin
/// ("Margin:105.00mm"), a blank line, "Menu" right-aligned.
pub fn ready_screen(margin_mm: f32) -> [String; 4] {
    ready_screen_at(margin_mm, false)
}

/// The ready screen with OpenDTF's soft labels (CAPTURE010 §5): "Menu" on
/// the right (ENTER) always, "Home" on the left (RETURN) while the carriage
/// is away from home.
pub fn ready_screen_at(margin_mm: f32, carriage_away: bool) -> [String; 4] {
    [
        centred("Ready"),
        format!("Margin:{margin_mm:.2}mm"),
        String::new(),
        soft_labels(if carriage_away { "Home" } else { "" }, "Menu"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_screen_layout() {
        let l = ready_screen(105.0);
        assert_eq!(l[0], "     Ready");
        assert_eq!(l[1], "Margin:105.00mm");
        assert_eq!(l[2], "");
        assert_eq!(l[3], "            Menu");
        assert_eq!(l[3].len(), 16);
        assert_eq!(ready_screen(98.5)[1], "Margin:98.50mm");
        assert_eq!(ready_screen_at(105.0, true)[3], "Home        Menu");
        assert_eq!(ready_screen_at(105.0, false), l);
        assert_eq!(soft_labels("Back", "OK"), "Back          OK");
        assert_eq!(soft_labels("", ""), " ".repeat(16));
        assert_eq!(soft_labels("x".repeat(20).as_str(), "y").len(), 16);
    }

    #[test]
    fn matches_captured_frame() {
        // Captured: "    Cancel      " on line 0, check byte 0xF3.
        let f = line_frame(0, "    Cancel");
        assert_eq!(
            f.to_vec(),
            hex("574c1a2080000000102020202043616e63656c202020202020f3")
        );
    }

    #[test]
    fn session_frames_match_capture() {
        assert_eq!(
            session_frame(0x3C).to_vec(),
            hex("574c10203c000000000000000000000f")
        );
        assert_eq!(
            session_frame(0).to_vec(),
            hex("574c10200000000000000000000000d3")
        );
    }

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }
}
