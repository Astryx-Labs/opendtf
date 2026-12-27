//! A minimal PDF 1.4 writer for print pages: one RGB image per page, placed
//! at its physical size on a page of the paper's exact size.
//!
//! Each page is a `/MediaBox` in points (1/72 in) and one image XObject
//! (`/DeviceRGB`, 8 bits, `/FlateDecode` via `miniz_oxide`), drawn with a
//! `cm` matrix that sizes it to `pixels / dpi × 72` points: nothing in the
//! file asks for scaling, so a viewer or driver that prints "actual size"
//! prints it at 100%. Pages are written as they come (one in memory at a
//! time); the page tree, cross-reference table and trailer follow at the
//! end. Structure per ISO 32000-1 §7.5 (file structure) and §8.9 (images).

use std::io::{self, Write};

use super::PageImage;

/// Writes a PDF a page at a time.
pub struct Writer<W: Write> {
    out: Counting<W>,
    /// Byte offset of each object, by number − 1.
    offsets: Vec<u64>,
    pages: Vec<u32>,
}

/// Object 1 is the catalog, 2 the page tree (written last).
const CATALOG: u32 = 1;
const PAGES: u32 = 2;

impl<W: Write> Writer<W> {
    pub fn new(w: W) -> io::Result<Self> {
        let mut out = Counting { w, n: 0 };
        // The binary comment marks the file as binary for transfer tools.
        out.write_all(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n")?;
        Ok(Self {
            out,
            offsets: vec![0, 0],
            pages: Vec::new(),
        })
    }

    fn begin(&mut self, n: u32) -> io::Result<()> {
        let i = n as usize - 1;
        if self.offsets.len() <= i {
            self.offsets.resize(i + 1, 0);
        }
        self.offsets[i] = self.out.n;
        writeln!(self.out, "{n} 0 obj")
    }

    fn next_id(&mut self) -> u32 {
        self.offsets.push(0);
        self.offsets.len() as u32
    }

    /// Add a page `w_pt × h_pt` with `img` at its position.
    pub fn page(&mut self, w_pt: f32, h_pt: f32, img: &PageImage) -> io::Result<()> {
        let (iw, ih) = img.image.dimensions();
        let (page, content, image) = (self.next_id(), self.next_id(), self.next_id());

        // The image.
        let data = miniz_oxide::deflate::compress_to_vec_zlib(img.image.as_raw(), 6);
        self.begin(image)?;
        write!(
            self.out,
            "<< /Type /XObject /Subtype /Image /Width {iw} /Height {ih} \
             /ColorSpace /DeviceRGB /BitsPerComponent 8 /Interpolate false \
             /Filter /FlateDecode /Length {} >>\nstream\n",
            data.len()
        )?;
        self.out.write_all(&data)?;
        self.out.write_all(b"\nendstream\nendobj\n")?;

        // Where it goes: PDF's origin is the bottom-left corner.
        let (w_in, h_in) = img.size_in();
        let (w, h) = (w_in * 72.0, h_in * 72.0);
        let x = img.x_in * 72.0;
        let y = h_pt - img.y_in * 72.0 - h;
        let ops = format!(
            "q\n{} 0 0 {} {} {} cm\n/Im0 Do\nQ\n",
            num(w),
            num(h),
            num(x),
            num(y)
        );
        self.begin(content)?;
        write!(
            self.out,
            "<< /Length {} >>\nstream\n{ops}endstream\nendobj\n",
            ops.len()
        )?;

        self.begin(page)?;
        write!(
            self.out,
            "<< /Type /Page /Parent {PAGES} 0 R /MediaBox [0 0 {} {}] \
             /Resources << /XObject << /Im0 {image} 0 R >> >> /Contents {content} 0 R >>\nendobj\n",
            num(w_pt),
            num(h_pt)
        )?;
        self.pages.push(page);
        Ok(())
    }

    /// The page tree, catalog, cross-reference table and trailer.
    pub fn finish(mut self) -> io::Result<W> {
        let kids: Vec<String> = self.pages.iter().map(|p| format!("{p} 0 R")).collect();
        self.begin(PAGES)?;
        write!(
            self.out,
            "<< /Type /Pages /Kids [{}] /Count {} >>\nendobj\n",
            kids.join(" "),
            self.pages.len()
        )?;
        self.begin(CATALOG)?;
        write!(
            self.out,
            "<< /Type /Catalog /Pages {PAGES} 0 R /ViewerPreferences << /PrintScaling /None >> >>\nendobj\n"
        )?;
        let xref = self.out.n;
        let n = self.offsets.len() + 1;
        write!(self.out, "xref\n0 {n}\n0000000000 65535 f \n")?;
        for o in &self.offsets {
            writeln!(self.out, "{o:010} 00000 n ")?;
        }
        write!(
            self.out,
            "trailer\n<< /Size {n} /Root {CATALOG} 0 R >>\nstartxref\n{xref}\n%%EOF\n"
        )?;
        self.out.w.flush()?;
        Ok(self.out.w)
    }
}

/// A number as PDF writes it: up to 4 decimals, no trailing zeros.
fn num(v: f32) -> String {
    let s = format!("{:.4}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// Counts bytes written (for the cross-reference offsets).
struct Counting<W: Write> {
    w: W,
    n: u64,
}

impl<W: Write> Write for Counting<W> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let k = self.w.write(b)?;
        self.n += k as u64;
        Ok(k)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.w.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::RgbImage;

    fn page(w: u32, h: u32, dpi: u32, x_in: f32, y_in: f32) -> PageImage {
        PageImage {
            image: RgbImage::from_pixel(w, h, image::Rgb([10, 20, 30])),
            dpi,
            x_in,
            y_in,
        }
    }

    #[test]
    fn the_image_is_placed_at_physical_size() {
        // 1 × 0.5 in at 300 dpi, 0.12 in from the top-left of Letter.
        let mut w = Writer::new(Vec::new()).unwrap();
        w.page(612.0, 792.0, &page(300, 150, 300, 0.12, 0.12))
            .unwrap();
        let pdf = w.finish().unwrap();
        let s = String::from_utf8_lossy(&pdf);
        assert!(s.contains("/MediaBox [0 0 612 792]"), "{s}");
        // 72 × 36 pt at x = 8.64, y = 792 − 8.64 − 36 = 747.36.
        assert!(s.contains("72 0 0 36 8.64 747.36 cm"), "{s}");
        assert!(s.contains("/PrintScaling /None"));
    }

    #[test]
    fn the_cross_reference_offsets_point_at_objects() {
        let mut w = Writer::new(Vec::new()).unwrap();
        w.page(612.0, 792.0, &page(30, 30, 300, 0.12, 0.12))
            .unwrap();
        w.page(612.0, 792.0, &page(30, 30, 300, 1.0, 1.0)).unwrap();
        let pdf = w.finish().unwrap();
        // The tail is ASCII; the image streams before it are binary.
        let at = pdf.windows(10).rposition(|w| w == b"startxref\n").unwrap();
        let tail = std::str::from_utf8(&pdf[at..]).unwrap();
        let start: usize = tail
            .rsplit("startxref\n")
            .next()
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let s = std::str::from_utf8(&pdf[start..]).unwrap();
        assert!(s.starts_with("xref\n0 9\n"), "{}", &s[..20]);
        let table: Vec<&str> = s.lines().skip(3).take(8).collect();
        for (i, l) in table.iter().enumerate() {
            let off: usize = l[..10].parse().unwrap();
            assert!(
                pdf[off..].starts_with(format!("{} 0 obj", i + 1).as_bytes()),
                "object {}",
                i + 1
            );
        }
        assert!(pdf.windows(8).any(|w| w == b"/Count 2"));
        assert!(s.ends_with("%%EOF\n"));
    }

    #[test]
    fn the_image_stream_inflates_to_the_pixels() {
        let p = page(4, 2, 300, 0.0, 0.0);
        let mut w = Writer::new(Vec::new()).unwrap();
        w.page(100.0, 100.0, &p).unwrap();
        let pdf = w.finish().unwrap();
        let i = pdf.windows(7).position(|w| w == b"stream\n").unwrap() + 7;
        let j = i + pdf[i..]
            .windows(10)
            .position(|w| w == b"\nendstream")
            .unwrap();
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&pdf[i..j]).unwrap();
        assert_eq!(raw, p.image.as_raw().as_slice());
    }

    #[test]
    fn numbers_are_short() {
        assert_eq!(num(612.0), "612");
        assert_eq!(num(8.64), "8.64");
        assert_eq!(num(595.2756), "595.2756");
        assert_eq!(num(-0.00001), "0");
    }
}
