//! A minimal PDF writer for one-page documents (the customer proof): text
//! in the standard Helvetica fonts (vector, no embedding), lines, filled
//! rectangles and RGB images (Flate-compressed image XObjects). Coordinates
//! are points from the top-left; the writer flips them for PDF.
//!
//! Helvetica's widths ([`text_width`]) are Arial's too, so a layout measured
//! here lines up the same when the page is drawn as an image with Arial.

use image::RgbImage;

/// Letter, points.
pub const LETTER: [f32; 2] = [612.0, 792.0];
/// A4, points.
pub const A4: [f32; 2] = [595.28, 841.89];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Font {
    Regular,
    Bold,
}

/// Where a text run is anchored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
}

/// One thing on the page.
#[derive(Debug, Clone)]
pub enum Op {
    /// Text with its baseline at `y`.
    Text {
        x: f32,
        y: f32,
        size: f32,
        font: Font,
        color: [u8; 3],
        align: Align,
        text: String,
    },
    Line {
        from: [f32; 2],
        to: [f32; 2],
        width: f32,
        color: [u8; 3],
    },
    Rect {
        at: [f32; 2],
        size: [f32; 2],
        color: [u8; 3],
    },
    /// Index into [`Page::images`], drawn into this box.
    Image {
        at: [f32; 2],
        size: [f32; 2],
        image: usize,
    },
}

/// A page to write.
#[derive(Debug, Clone, Default)]
pub struct Page {
    /// Width and height, points.
    pub size: [f32; 2],
    pub ops: Vec<Op>,
    pub images: Vec<RgbImage>,
    pub title: String,
}

/// Helvetica advance widths for WinAnsi 32..=126, 1/1000 em.
const WIDTHS: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];
/// Helvetica-Bold, the same range.
const BOLD_WIDTHS: [u16; 95] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611, 975, 722, 722, 722, 722, 667,
    611, 778, 722, 278, 556, 722, 611, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 333, 278, 333, 584, 556, 333, 556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556,
    278, 889, 611, 611, 611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, 389, 280, 389, 584,
];

/// A character in WinAnsiEncoding (`?` when it has none).
pub fn win_ansi(c: char) -> u8 {
    match c {
        ' '..='~' => c as u8,
        '\u{a0}'..='\u{ff}' => c as u32 as u8,
        '€' => 0x80,
        '‚' => 0x82,
        '„' => 0x84,
        '…' => 0x85,
        '‘' => 0x91,
        '’' => 0x92,
        '“' => 0x93,
        '”' => 0x94,
        '•' => 0x95,
        '–' => 0x96,
        '—' => 0x97,
        '™' => 0x99,
        '−' => b'-',
        '\u{2009}' | '\u{202f}' => b' ',
        _ => b'?',
    }
}

/// Width of one WinAnsi code, 1/1000 em.
fn width_of(b: u8, font: Font) -> f32 {
    let t = match font {
        Font::Regular => &WIDTHS,
        Font::Bold => &BOLD_WIDTHS,
    };
    match b {
        32..=126 => t[(b - 32) as usize] as f32,
        0x80 => 556.0,
        0x85 | 0x97 => 1000.0,
        0x91 | 0x92 => 222.0,
        0x93 | 0x94 => 333.0,
        0x95 => 350.0,
        0x96 => 556.0,
        0x99 => 1000.0,
        0xa0 => 278.0,
        0xb7 => 278.0,
        0xd7 => 584.0,
        0xb0 => 400.0,
        0xa9 | 0xae => 737.0,
        // Accented letters: about a lowercase letter.
        _ => 556.0,
    }
}

/// The width of `text` in points at `size`.
pub fn text_width(text: &str, size: f32, font: Font) -> f32 {
    text.chars()
        .map(|c| width_of(win_ansi(c), font))
        .sum::<f32>()
        * size
        / 1000.0
}

/// Break `text` into lines at most `width` points wide (at spaces; a word
/// longer than the line stands alone).
pub fn wrap(text: &str, size: f32, font: Font, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let mut cur = String::new();
        for word in para.split_whitespace() {
            let next = if cur.is_empty() {
                word.to_string()
            } else {
                format!("{cur} {word}")
            };
            if !cur.is_empty() && text_width(&next, size, font) > width {
                lines.push(std::mem::take(&mut cur));
                cur = word.to_string();
            } else {
                cur = next;
            }
        }
        lines.push(cur);
    }
    lines
}

/// A PDF string literal: WinAnsi bytes, `( ) \` escaped.
fn literal(text: &str) -> Vec<u8> {
    let mut out = vec![b'('];
    for c in text.chars() {
        let b = win_ansi(c);
        if matches!(b, b'(' | b')' | b'\\') {
            out.push(b'\\');
        }
        out.push(b);
    }
    out.push(b')');
    out
}

fn num(v: f32) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

fn rgb(c: [u8; 3]) -> String {
    c.map(|v| num(v as f32 / 255.0)).join(" ")
}

impl Page {
    /// The content stream.
    fn content(&self) -> Vec<u8> {
        let h = self.size[1];
        let mut c: Vec<u8> = Vec::new();
        for op in &self.ops {
            match op {
                Op::Rect { at, size, color } => {
                    c.extend(
                        format!(
                            "{} rg {} {} {} {} re f\n",
                            rgb(*color),
                            num(at[0]),
                            num(h - at[1] - size[1]),
                            num(size[0]),
                            num(size[1])
                        )
                        .bytes(),
                    );
                }
                Op::Line {
                    from,
                    to,
                    width,
                    color,
                } => {
                    c.extend(
                        format!(
                            "{} RG {} w {} {} m {} {} l S\n",
                            rgb(*color),
                            num(*width),
                            num(from[0]),
                            num(h - from[1]),
                            num(to[0]),
                            num(h - to[1])
                        )
                        .bytes(),
                    );
                }
                Op::Image { at, size, image } => {
                    c.extend(
                        format!(
                            "q {} 0 0 {} {} {} cm /Im{} Do Q\n",
                            num(size[0]),
                            num(size[1]),
                            num(at[0]),
                            num(h - at[1] - size[1]),
                            image + 1
                        )
                        .bytes(),
                    );
                }
                Op::Text {
                    x,
                    y,
                    size,
                    font,
                    color,
                    align,
                    text,
                } => {
                    let x = match align {
                        Align::Left => *x,
                        Align::Right => *x - text_width(text, *size, *font),
                    };
                    let f = match font {
                        Font::Regular => "F1",
                        Font::Bold => "F2",
                    };
                    c.extend(
                        format!(
                            "BT /{f} {} Tf {} rg {} {} Td ",
                            num(*size),
                            rgb(*color),
                            num(x),
                            num(h - y)
                        )
                        .bytes(),
                    );
                    c.extend(literal(text));
                    c.extend(b" Tj ET\n");
                }
            }
        }
        c
    }

    /// The whole file.
    pub fn to_pdf(&self) -> Vec<u8> {
        let mut out: Vec<u8> = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
        let mut offsets: Vec<usize> = Vec::new();
        let mut obj = |out: &mut Vec<u8>, body: &[u8]| {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n", offsets.len()).bytes());
            out.extend(body);
            out.extend(b"\nendobj\n");
        };
        let n_img = self.images.len();
        // 1 catalog, 2 pages, 3 page, 4 content, 5 F1, 6 F2, 7 info, 8.. images.
        obj(&mut out, b"<< /Type /Catalog /Pages 2 0 R >>");
        obj(&mut out, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
        let xobjects: String = (0..n_img)
            .map(|i| format!("/Im{} {} 0 R ", i + 1, 8 + i))
            .collect();
        obj(
            &mut out,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] \
                 /Resources << /Font << /F1 5 0 R /F2 6 0 R >> /XObject << {xobjects}>> \
                 /ProcSet [/PDF /Text /ImageC] >> /Contents 4 0 R >>",
                num(self.size[0]),
                num(self.size[1])
            )
            .as_bytes(),
        );
        let content = self.content();
        let mut body = format!("<< /Length {} >>\nstream\n", content.len()).into_bytes();
        body.extend(&content);
        body.extend(b"\nendstream");
        obj(&mut out, &body);
        for base in ["Helvetica", "Helvetica-Bold"] {
            obj(
                &mut out,
                format!(
                    "<< /Type /Font /Subtype /Type1 /BaseFont /{base} /Encoding /WinAnsiEncoding >>"
                )
                .as_bytes(),
            );
        }
        let mut info = b"<< /Producer (OpenDTF) /Title ".to_vec();
        info.extend(literal(&self.title));
        info.extend(b" >>");
        obj(&mut out, &info);
        for img in &self.images {
            let data = miniz_oxide::deflate::compress_to_vec_zlib(img.as_raw(), 6);
            let mut body = format!(
                "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB \
                 /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>\nstream\n",
                img.width(),
                img.height(),
                data.len()
            )
            .into_bytes();
            body.extend(&data);
            body.extend(b"\nendstream");
            obj(&mut out, &body);
        }
        let xref = out.len();
        let n = offsets.len() + 1;
        out.extend(format!("xref\n0 {n}\n0000000000 65535 f \n").bytes());
        for o in &offsets {
            out.extend(format!("{o:010} 00000 n \n").bytes());
        }
        out.extend(
            format!("trailer\n<< /Size {n} /Root 1 0 R /Info 7 0 R >>\nstartxref\n{xref}\n%%EOF\n")
                .bytes(),
        );
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Page {
        let img = RgbImage::from_fn(40, 20, |x, _| {
            if x < 20 {
                image::Rgb([200, 30, 30])
            } else {
                image::Rgb([20, 30, 200])
            }
        });
        Page {
            size: LETTER,
            title: "Proof (test)".into(),
            images: vec![img],
            ops: vec![
                Op::Rect {
                    at: [0.0, 0.0],
                    size: LETTER,
                    color: [255, 255, 255],
                },
                Op::Image {
                    at: [100.0, 100.0],
                    size: [400.0, 200.0],
                    image: 0,
                },
                Op::Text {
                    x: 54.0,
                    y: 72.0,
                    size: 18.0,
                    font: Font::Bold,
                    color: [0, 0, 0],
                    align: Align::Left,
                    text: "Sample Shop (draft) \\ 6.00 × 8.59 in · $3.25".into(),
                },
                Op::Text {
                    x: 558.0,
                    y: 72.0,
                    size: 10.0,
                    font: Font::Regular,
                    color: [90, 90, 90],
                    align: Align::Right,
                    text: "Proof".into(),
                },
                Op::Line {
                    from: [54.0, 700.0],
                    to: [300.0, 700.0],
                    width: 0.75,
                    color: [0, 0, 0],
                },
            ],
        }
    }

    fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
        hay.windows(needle.len()).position(|w| w == needle)
    }

    /// The structure: header, objects at the offsets the xref gives, a
    /// trailer pointing at the xref, and the page size.
    #[test]
    fn the_file_is_a_well_formed_one_page_pdf() {
        let bytes = page().to_pdf();
        assert!(bytes.starts_with(b"%PDF-1.4\n"));
        assert!(bytes.ends_with(b"%%EOF\n"));
        let sx = find(&bytes, b"startxref\n").unwrap();
        let tail = std::str::from_utf8(&bytes[sx + 10..]).unwrap();
        let xref: usize = tail.lines().next().unwrap().parse().unwrap();
        assert!(bytes[xref..].starts_with(b"xref\n0 9\n"), "8 objects");
        let table = std::str::from_utf8(&bytes[xref..sx]).unwrap();
        for (i, line) in table.lines().skip(3).take(8).enumerate() {
            let off: usize = line[..10].parse().unwrap();
            let head = format!("{} 0 obj", i + 1);
            assert!(
                bytes[off..].starts_with(head.as_bytes()),
                "object {}",
                i + 1
            );
        }
        assert!(find(&bytes, b"/MediaBox [0 0 612 792]").is_some());
        assert!(find(&bytes, b"/Count 1").is_some());
        assert!(find(&bytes, b"/BaseFont /Helvetica ").is_some());
        // Text is vector: the string is in the content stream, escaped.
        assert!(
            find(
                &bytes,
                b"(Sample Shop \\(draft\\) \\\\ 6.00 \xd7 8.59 in \xb7 $3.25) Tj"
            )
            .is_some()
        );
    }

    /// The image is embedded as it was given (Flate RGB).
    #[test]
    fn the_image_is_embedded() {
        let p = page();
        let bytes = p.to_pdf();
        let at = find(&bytes, b"/Subtype /Image /Width 40 /Height 20").unwrap();
        let start = at + find(&bytes[at..], b"stream\n").unwrap() + 7;
        let end = start + find(&bytes[start..], b"\nendstream").unwrap();
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&bytes[start..end]).unwrap();
        assert_eq!(raw, p.images[0].as_raw().to_vec());
        assert!(find(&bytes, b"/Im1 Do").is_some());
    }

    /// Our own PDF reader (File › Add artwork) opens it at Letter size and
    /// draws the image where it was put.
    #[test]
    fn the_app_s_pdf_reader_opens_it() {
        let bytes = page().to_pdf();
        let art = opendtf_rip::vector::VectorArt::from_bytes(
            opendtf_rip::vector::VectorKind::Pdf,
            bytes,
            std::path::Path::new("proof.pdf"),
        )
        .unwrap();
        assert!((art.size_mm[0] - 215.9).abs() < 0.1 && (art.size_mm[1] - 279.4).abs() < 0.1);
        let img = art.rasterize(612).unwrap();
        // 1 px per point: the red half of the image at (200, 200), blue at (400, 200).
        let red = img.get_pixel(200, 200);
        let blue = img.get_pixel(400, 200);
        assert!(red[0] > 150 && red[2] < 80, "{red:?}");
        assert!(blue[2] > 150 && blue[0] < 80, "{blue:?}");
        // White page elsewhere.
        assert!(img.get_pixel(20, 400)[0] > 240);
    }

    #[test]
    fn widths_and_wrapping() {
        assert!((text_width("Hello", 10.0, Font::Regular) - 22.78).abs() < 0.01);
        assert!(text_width("Hello", 10.0, Font::Bold) > text_width("Hello", 10.0, Font::Regular));
        let lines = wrap(
            "Colors on screen may differ slightly from the print.",
            10.0,
            Font::Regular,
            120.0,
        );
        assert!(lines.len() >= 2);
        for l in &lines {
            assert!(text_width(l, 10.0, Font::Regular) <= 120.0, "{l}");
        }
        assert_eq!(
            lines.join(" "),
            "Colors on screen may differ slightly from the print."
        );
    }
}
