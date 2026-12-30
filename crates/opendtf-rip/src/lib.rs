//! RIP pipeline building blocks. All of these work without a printer.
//!
//! Pipeline: separation (ICC via lcms2 in [`color`], or the built-in
//! [`separation::naive_cmyk`]) → white underbase → halftone per channel →
//! weave into bands (opendtf-head) → encode (opendtf-protocol).

pub mod art_halftone;
pub mod bgmask;
pub mod builtin_m1630;
pub mod builtin_m1630_original;
pub mod builtin_m1630_pro1080;
pub mod builtin_m1630_pro_sml1080;
pub mod choke_sheet;
pub mod color;
pub mod edges;
pub mod edit;
pub mod escp;
pub mod export;
pub mod filters;
pub mod halftone;
pub mod histogram;
pub mod job;
pub mod knockout;
pub mod lpi_sheet;
pub mod lut;
pub mod par;
pub mod resample;
pub mod separation;
pub mod spot;
pub mod sysprint;
pub mod tone;
pub mod underbase;
pub mod vector;

/// One 8-bit coverage plane (0 = no ink, 255 = full ink), row-major.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plane {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

impl Plane {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            data: vec![0; width * height],
        }
    }

    #[inline]
    pub fn get(&self, x: usize, y: usize) -> u8 {
        self.data[y * self.width + x]
    }

    #[inline]
    pub fn set(&mut self, x: usize, y: usize, v: u8) {
        self.data[y * self.width + x] = v;
    }

    /// Render as a grayscale image where ink = dark, for previews.
    pub fn to_preview(&self) -> image::GrayImage {
        image::GrayImage::from_fn(self.width as u32, self.height as u32, |x, y| {
            image::Luma([255 - self.get(x as usize, y as usize)])
        })
    }
}
