//! ICC color management (LittleCMS via the `lcms2` crate).
//!
//! The pipeline, when a printer profile is loaded:
//!
//! ```text
//! RGB image ─(source profile: embedded / sRGB / Adobe RGB / Display P3 / file)
//!           ─(rendering intent, optional black point compensation)
//!           ─▶ printer CMYK  (the profile's device values, "linearised" space)
//!           ─(calibration: per-channel linearisation curve + clip)   [switchable]
//!           ─(total ink limit on the raw ink sum)                    [switchable]
//!           ─▶ K C M Y planes  → the job's dot cap / ink volume → halftone
//! ```
//!
//! With [`ColorChain::Reference`] (like Colorbox), the first step is instead
//! source RGB → a CMYK reference (e.g. ISO Coated v2) → the package's device
//! link → printer CMYK; calibration and ink limit follow as above.
//!
//! White is not part of the ICC profile (the vendor's "CMYK+W" profile is a
//! plain 4-channel CMYK output profile; white is a separate coat). The white
//! underbase keeps coming from the artwork's alpha and luma
//! ([`crate::underbase`]), so choke, dark-shirt reduction and Normal/Double
//! white work exactly as before.
//!
//! Without a printer profile the job builder keeps using the built-in
//! [`crate::separation::naive_cmyk`], byte-identical to earlier builds.
//!
//! Vendor profile packages (`.pmm`) are zip archives holding the printer ICC,
//! `PrinterCalibration.xml` and optional device links. See
//! `tools/color/PROFILE_NOTES.md` for the structure. Profile data is only ever
//! read at run time from the user's own files.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use image::{DynamicImage, ImageDecoder, ImageReader, RgbaImage};
use lcms2::{
    CIExyY, CIExyYTRIPLE, ColorSpaceSignature, DisallowCache, Flags, GlobalContext, InfoType,
    Locale, PixelFormat, Profile, ProfileClassSignature, ToneCurve, Transform,
};

use crate::Plane;
use crate::separation::Cmyk;

#[derive(Debug, thiserror::Error)]
pub enum ColorError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("profile package: {0}")]
    Package(String),
    #[error("calibration: {0}")]
    Calibration(String),
    #[error("ICC profile: {0}")]
    Profile(String),
}

// ── intents ───────────────────────────────────────────────────────────

/// ICC rendering intent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Intent {
    #[default]
    Perceptual,
    RelativeColorimetric,
    Saturation,
    AbsoluteColorimetric,
}

impl Intent {
    pub const ALL: [Intent; 4] = [
        Intent::Perceptual,
        Intent::RelativeColorimetric,
        Intent::Saturation,
        Intent::AbsoluteColorimetric,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Intent::Perceptual => "Perceptual",
            Intent::RelativeColorimetric => "Relative colorimetric",
            Intent::Saturation => "Saturation",
            Intent::AbsoluteColorimetric => "Absolute colorimetric",
        }
    }

    fn lcms(self) -> lcms2::Intent {
        match self {
            Intent::Perceptual => lcms2::Intent::Perceptual,
            Intent::RelativeColorimetric => lcms2::Intent::RelativeColorimetric,
            Intent::Saturation => lcms2::Intent::Saturation,
            Intent::AbsoluteColorimetric => lcms2::Intent::AbsoluteColorimetric,
        }
    }
}

/// sRGB artwork → an RGB output profile, for printers driven through their
/// own driver (system printers). Built once per job; it
/// holds no cache, so pages can share it across threads.
pub struct RgbOutput {
    xf: Transform<[u8; 3], [u8; 3], GlobalContext, DisallowCache>,
}

impl RgbOutput {
    /// Black point compensation is on, except for absolute colorimetric.
    pub fn new(dest: &IccProfile, intent: Intent) -> Result<Self, ColorError> {
        if !dest.is_rgb() {
            return Err(ColorError::Profile(format!(
                "{} isn't an RGB profile (a desktop printer's driver takes RGB)",
                dest.name
            )));
        }
        let flags = if intent == Intent::AbsoluteColorimetric {
            Flags::NO_CACHE
        } else {
            Flags::NO_CACHE | Flags::BLACKPOINT_COMPENSATION
        };
        let src = Builtin::Srgb.profile().open();
        let xf = Transform::new_flags_context(
            GlobalContext::new(),
            &src,
            PixelFormat::RGB_8,
            &dest.open(),
            PixelFormat::RGB_8,
            intent.lcms(),
            flags,
        )
        .map_err(|e| ColorError::Profile(format!("can't build the output transform: {e}")))?;
        Ok(Self { xf })
    }

    /// Convert pixels in place.
    pub fn apply(&self, px: &mut [[u8; 3]]) {
        self.xf.transform_in_place(px);
    }
}

// ── profiles ──────────────────────────────────────────────────────────

/// A validated ICC profile kept as bytes (cheap to share, hashable for the
/// transform cache). lcms profile handles are opened only to build transforms.
#[derive(Clone)]
pub struct IccProfile {
    pub name: String,
    data: Arc<[u8]>,
    id: u64,
    rgb: bool,
    cmyk_output: bool,
    cmyk_link: bool,
}

impl std::fmt::Debug for IccProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "IccProfile({:?}, {} bytes)", self.name, self.data.len())
    }
}

impl PartialEq for IccProfile {
    fn eq(&self, o: &Self) -> bool {
        self.id == o.id && self.data.len() == o.data.len()
    }
}

impl IccProfile {
    /// Parse and validate. `fallback_name` is used when the profile has no
    /// description.
    pub fn from_bytes(data: Vec<u8>, fallback_name: &str) -> Result<Self, ColorError> {
        let p = Profile::new_icc(&data).map_err(|e| ColorError::Profile(e.to_string()))?;
        let name = p
            .info(InfoType::Description, Locale::none())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| fallback_name.to_string());
        let rgb = matches!(p.color_space(), ColorSpaceSignature::RgbData);
        let cmyk_output = matches!(p.color_space(), ColorSpaceSignature::CmykData)
            && matches!(p.device_class(), ProfileClassSignature::OutputClass);
        // A device link's "PCS" field holds its output color space.
        let cmyk_link = matches!(p.color_space(), ColorSpaceSignature::CmykData)
            && matches!(p.pcs(), ColorSpaceSignature::CmykData)
            && matches!(p.device_class(), ProfileClassSignature::LinkClass);
        let mut h = DefaultHasher::new();
        data.hash(&mut h);
        Ok(Self {
            name,
            id: h.finish(),
            data: data.into(),
            rgb,
            cmyk_output,
            cmyk_link,
        })
    }

    pub fn load(path: &Path) -> Result<Self, ColorError> {
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self::from_bytes(std::fs::read(path)?, &name)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.data
    }

    /// An RGB profile (usable as a source for RGB artwork).
    pub fn is_rgb(&self) -> bool {
        self.rgb
    }

    /// A CMYK output (printer) profile.
    pub fn is_cmyk_output(&self) -> bool {
        self.cmyk_output
    }

    /// A CMYK → CMYK device link.
    pub fn is_cmyk_link(&self) -> bool {
        self.cmyk_link
    }

    fn open(&self) -> Profile {
        Profile::new_icc(&self.data).expect("validated in from_bytes")
    }
}

/// Built-in RGB working spaces, created in code with LittleCMS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Builtin {
    Srgb,
    AdobeRgb,
    DisplayP3,
}

impl Builtin {
    pub fn profile(self) -> Arc<IccProfile> {
        static CACHE: OnceLock<Mutex<HashMap<Builtin, Arc<IccProfile>>>> = OnceLock::new();
        let mut m = CACHE.get_or_init(Default::default).lock().unwrap();
        m.entry(self)
            .or_insert_with(|| {
                let (name, p) = match self {
                    Builtin::Srgb => ("sRGB", Profile::new_srgb()),
                    Builtin::AdobeRgb => ("Adobe RGB (1998)", adobe_rgb()),
                    Builtin::DisplayP3 => ("Display P3", display_p3()),
                };
                let bytes = p.icc().expect("built-in profile serialises");
                let mut icc = IccProfile::from_bytes(bytes, name).expect("built-in profile");
                icc.name = name.to_string();
                Arc::new(icc)
            })
            .clone()
    }
}

const D65: CIExyY = CIExyY {
    x: 0.3127,
    y: 0.3290,
    Y: 1.0,
};

fn xyy(x: f64, y: f64) -> CIExyY {
    CIExyY { x, y, Y: 1.0 }
}

fn adobe_rgb() -> Profile {
    let g = ToneCurve::new(563.0 / 256.0);
    let prim = CIExyYTRIPLE {
        Red: xyy(0.64, 0.33),
        Green: xyy(0.21, 0.71),
        Blue: xyy(0.15, 0.06),
    };
    Profile::new_rgb(&D65, &prim, &[&g, &g, &g]).expect("Adobe RGB")
}

fn display_p3() -> Profile {
    // sRGB transfer curve (ICC parametric type 4).
    let g = ToneCurve::new_parametric(4, &[2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045])
        .expect("sRGB curve");
    let prim = CIExyYTRIPLE {
        Red: xyy(0.680, 0.320),
        Green: xyy(0.265, 0.690),
        Blue: xyy(0.150, 0.060),
    };
    Profile::new_rgb(&D65, &prim, &[&g, &g, &g]).expect("Display P3")
}

/// Where the artwork's colors are defined.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum SourceProfile {
    /// The profile embedded in the image (PNG iCCP, JPEG APP2, TIFF tag 34675);
    /// sRGB when there is none.
    #[default]
    Embedded,
    Srgb,
    AdobeRgb,
    DisplayP3,
    /// A user-chosen RGB profile file.
    File(Arc<IccProfile>),
}

impl SourceProfile {
    pub fn name(&self) -> String {
        match self {
            SourceProfile::Embedded => "Embedded (else sRGB)".into(),
            SourceProfile::Srgb => "sRGB".into(),
            SourceProfile::AdobeRgb => "Adobe RGB (1998)".into(),
            SourceProfile::DisplayP3 => "Display P3".into(),
            SourceProfile::File(p) => p.name.clone(),
        }
    }
}

// ── calibration (PrinterCalibration.xml) ──────────────────────────────

/// A piecewise-linear response curve, x and y in 0..=1.
#[derive(Debug, Clone, PartialEq)]
pub struct Curve {
    pts: Vec<(f32, f32)>,
}

impl Curve {
    pub fn new(mut pts: Vec<(f32, f32)>) -> Option<Self> {
        pts.retain(|(x, y)| x.is_finite() && y.is_finite());
        pts.sort_by(|a, b| a.0.total_cmp(&b.0));
        (pts.len() >= 2).then_some(Self { pts })
    }

    pub fn eval(&self, x: f32) -> f32 {
        let p = &self.pts;
        let x = x.clamp(p[0].0, p[p.len() - 1].0);
        let i = p.partition_point(|q| q.0 < x).clamp(1, p.len() - 1);
        let (a, b) = (p[i - 1], p[i]);
        let t = if b.0 > a.0 {
            (x - a.0) / (b.0 - a.0)
        } else {
            1.0
        };
        (a.1 + t * (b.1 - a.1)).clamp(0.0, 1.0)
    }

    /// Smallest x with `eval(x) >= y` (the curves are monotone rising), by
    /// bisection. Used to map raw ink back to the profile's space for proofs.
    pub fn invert(&self, y: f32) -> f32 {
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        if self.eval(hi) <= y {
            return hi;
        }
        for _ in 0..24 {
            let mid = 0.5 * (lo + hi);
            if self.eval(mid) < y {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        hi
    }
}

/// Channel order used throughout this module for calibration data.
pub const INKS: [&str; 5] = ["Black", "Cyan", "Magenta", "Yellow", "White"];

/// What we use from `PrinterCalibration.xml`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Calibration {
    pub media: Option<String>,
    pub mode: Option<String>,
    /// Linearisation (`ResultCurve`) per ink, K C M Y W: device value → ink.
    pub curves: [Option<Curve>; 5],
    /// Per-ink maximum (`Clip`, percent → 0..=1), K C M Y W.
    pub clip: [f32; 5],
    /// `Linearization/Settings/TotalInkLimit`, percent of one solid ink.
    pub total_ink_limit: Option<f32>,
    /// Informational: `SpotBlackStart` (black generation start, %).
    pub black_start: Option<f32>,
}

fn child<'a, 'i>(n: roxmltree::Node<'a, 'i>, name: &str) -> Option<roxmltree::Node<'a, 'i>> {
    n.children()
        .find(|c| c.is_element() && c.tag_name().name() == name)
}

fn text(n: Option<roxmltree::Node<'_, '_>>) -> Option<String> {
    n.and_then(|n| n.text())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(String::from)
}

fn num(n: Option<roxmltree::Node<'_, '_>>) -> Option<f32> {
    text(n).and_then(|t| t.parse::<f32>().ok())
}

impl Calibration {
    pub fn parse(xml: &str) -> Result<Self, ColorError> {
        let doc =
            roxmltree::Document::parse(xml).map_err(|e| ColorError::Calibration(e.to_string()))?;
        let root = doc.root_element();
        if root.tag_name().name() != "PrinterCalibration" {
            return Err(ColorError::Calibration(format!(
                "root element is <{}>, expected <PrinterCalibration>",
                root.tag_name().name()
            )));
        }
        let mut cal = Calibration {
            media: text(child(root, "Media")),
            mode: text(child(root, "Mode")),
            clip: [1.0; 5],
            black_start: num(child(root, "SpotBlackStart")),
            ..Default::default()
        };
        let lin = child(root, "Linearization");
        cal.total_ink_limit = lin
            .and_then(|l| child(l, "Settings"))
            .and_then(|s| num(child(s, "TotalInkLimit")))
            .filter(|v| *v > 0.0);
        let colors = lin
            .and_then(|l| child(l, "ColorSet"))
            .into_iter()
            .flat_map(|cs| cs.children().filter(|c| c.has_tag_name("Color")));
        for color in colors {
            let inks = child(color, "InkSet")
                .into_iter()
                .flat_map(|s| s.children().filter(|c| c.has_tag_name("Ink")));
            for ink in inks {
                let Some(i) = ink
                    .attribute("Name")
                    .and_then(|n| INKS.iter().position(|k| k.eq_ignore_ascii_case(n)))
                else {
                    continue;
                };
                if let Some(c) = num(child(ink, "Clip")) {
                    cal.clip[i] = (c / 100.0).clamp(0.0, 1.0);
                }
                let pts: Vec<(f32, f32)> = child(ink, "ResultCurve")
                    .into_iter()
                    .flat_map(|rc| rc.children().filter(|c| c.has_tag_name("Node")))
                    .filter_map(|n| {
                        Some((
                            n.attribute("X")?.parse().ok()?,
                            n.attribute("Y")?.parse().ok()?,
                        ))
                    })
                    .collect();
                cal.curves[i] = Curve::new(pts);
            }
        }
        if cal.curves[..4].iter().all(Option::is_none) {
            return Err(ColorError::Calibration(
                "no K/C/M/Y linearisation curves (Linearization/ColorSet/Color/InkSet/Ink/ResultCurve)"
                    .into(),
            ));
        }
        Ok(cal)
    }

    /// Device value (profile output) → raw ink, per channel (0 = K .. 4 = W).
    pub fn apply(&self, ch: usize, v: f32) -> f32 {
        let v = self.curves[ch].as_ref().map_or(v, |c| c.eval(v));
        v.min(self.clip[ch])
    }

    /// Raw ink → the device value that produces it (for proofs).
    pub fn unapply(&self, ch: usize, raw: f32) -> f32 {
        self.curves[ch].as_ref().map_or(raw, |c| c.invert(raw))
    }
}

// ── printer profile (.pmm package or .icc) ────────────────────────────

/// The printer's output profile and, from a vendor package, its calibration.
#[derive(Debug, Clone)]
pub struct PrinterProfile {
    /// Display name (the ICC description, plus the media from a package).
    pub name: String,
    pub path: PathBuf,
    pub icc: IccProfile,
    pub calibration: Option<Calibration>,
    /// CMYK→CMYK "normalization" device link from the package (reference
    /// CMYK, e.g. ISO Coated v2 → printer CMYK). Used by
    /// [`ColorChain::Reference`].
    pub device_link: Option<DeviceLink>,
}

impl PartialEq for PrinterProfile {
    fn eq(&self, o: &Self) -> bool {
        self.icc == o.icc
            && self.calibration == o.calibration
            && self.device_link.as_ref().map(|l| l.icc.id)
                == o.device_link.as_ref().map(|l| l.icc.id)
    }
}

/// The package's normalization device link.
#[derive(Debug, Clone)]
pub struct DeviceLink {
    /// Member name in the package.
    pub name: String,
    /// The CMYK space the link expects as input
    /// (`Tunings/Tuning/Normalization`, e.g. "ISO Coated v2 (ECI)").
    pub normalization: Option<String>,
    /// The tuning it belongs to (`Tuning@ID`, e.g. "Perceptual").
    pub tuning: Option<String>,
    /// The link itself, when it is in the package and is a CMYK → CMYK link.
    pub icc: Arc<IccProfile>,
}

impl DeviceLink {
    /// Whether this link was made for `reference` (its normalization space
    /// names the reference's description or file name, ignoring case,
    /// spaces and punctuation). A link without a recorded normalization
    /// space is taken as matching.
    pub fn accepts(&self, reference: &ReferenceProfile) -> bool {
        let Some(space) = self.normalization.as_deref() else {
            return true;
        };
        let norm = |t: &str| {
            t.chars()
                .filter(char::is_ascii_alphanumeric)
                .map(|c| c.to_ascii_lowercase())
                .collect::<String>()
        };
        let want = norm(space);
        let stem = reference
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        !want.is_empty()
            && [norm(&reference.icc.name), norm(&stem)]
                .iter()
                .any(|h| h.contains(&want))
    }
}

impl PrinterProfile {
    /// Load a vendor package (`.pmm`, a zip) or a bare `.icc`/`.icm`.
    pub fn load(path: &Path) -> Result<Self, ColorError> {
        let data = std::fs::read(path)?;
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut p = if data.starts_with(b"PK\x03\x04") {
            Self::from_package(&data, &stem)?
        } else {
            let icc = IccProfile::from_bytes(data, &stem)?;
            Self::from_parts(icc, None)?
        };
        p.path = path.to_path_buf();
        Ok(p)
    }

    /// A printer profile from an ICC and optional calibration.
    pub fn from_parts(
        icc: IccProfile,
        calibration: Option<Calibration>,
    ) -> Result<Self, ColorError> {
        if !icc.cmyk_output {
            return Err(ColorError::Profile(format!(
                "“{}” is not a CMYK printer (output) profile",
                icc.name
            )));
        }
        let name = match calibration.as_ref().and_then(|c| c.media.as_deref()) {
            Some(m) => format!("{} · {m}", icc.name),
            None => icc.name.clone(),
        };
        Ok(Self {
            name,
            path: PathBuf::new(),
            icc,
            calibration,
            device_link: None,
        })
    }

    fn from_package(zip: &[u8], stem: &str) -> Result<Self, ColorError> {
        let files = unzip(zip)?;
        let find = |name: &str| files.iter().find(|(n, _)| n == name).map(|(_, d)| d);
        let xml = files
            .iter()
            .find(|(n, _)| n.to_ascii_lowercase().ends_with("printercalibration.xml"));
        let (calibration, printer_icc, link) = match xml {
            Some((_, d)) => {
                let s = std::str::from_utf8(d)
                    .map_err(|_| ColorError::Calibration("not UTF-8".into()))?;
                let doc = roxmltree::Document::parse(s)
                    .map_err(|e| ColorError::Calibration(e.to_string()))?;
                let first = |tag: &str| {
                    doc.descendants()
                        .find(|n| n.has_tag_name(tag))
                        .and_then(|n| n.text())
                        .map(|t| t.trim().to_string())
                };
                let tuning = doc.descendants().find(|n| n.has_tag_name("Tuning"));
                let link = first("DeviceLink").map(|name| {
                    let in_tuning = |tag: &str| {
                        tuning
                            .and_then(|t| t.descendants().find(|n| n.has_tag_name(tag)))
                            .and_then(|n| n.text())
                            .map(|t| t.trim().to_string())
                            .filter(|t| !t.is_empty())
                    };
                    (
                        name,
                        in_tuning("Normalization"),
                        tuning.and_then(|t| t.attribute("ID")).map(String::from),
                    )
                });
                (Some(Calibration::parse(s)?), first("PrinterICC"), link)
            }
            None => (None, None, None),
        };
        // The named printer ICC, else the first CMYK output profile inside.
        let named = printer_icc
            .as_deref()
            .and_then(find)
            .map(|d| IccProfile::from_bytes(d.clone(), stem))
            .transpose()?;
        let icc = match named {
            Some(p) => p,
            None => files
                .iter()
                .filter(|(n, _)| {
                    let n = n.to_ascii_lowercase();
                    n.ends_with(".icc") || n.ends_with(".icm")
                })
                .filter_map(|(_, d)| IccProfile::from_bytes(d.clone(), stem).ok())
                .find(|p| p.cmyk_output)
                .ok_or_else(|| {
                    ColorError::Package("no CMYK printer profile in the package".into())
                })?,
        };
        let mut p = Self::from_parts(icc, calibration)?;
        // The link is optional: a missing or unusable one only disables the
        // reference chain's link step (it then goes through the PCS).
        p.device_link = link.and_then(|(name, normalization, tuning)| {
            let icc = IccProfile::from_bytes(find(&name)?.clone(), &name).ok()?;
            icc.is_cmyk_link().then(|| DeviceLink {
                name,
                normalization,
                tuning,
                icc: Arc::new(icc),
            })
        });
        Ok(p)
    }
}

// ── reference chain (Colorbox-style) ──────────────────────────────────

/// A CMYK reference ("normalization") profile, e.g. the ECI's ISO Coated v2.
/// RGB artwork is first separated into this CMYK, then the package's device
/// link maps that to the printer's CMYK.
#[derive(Debug, Clone)]
pub struct ReferenceProfile {
    pub path: PathBuf,
    pub icc: Arc<IccProfile>,
}

impl PartialEq for ReferenceProfile {
    fn eq(&self, o: &Self) -> bool {
        self.icc == o.icc
    }
}

impl ReferenceProfile {
    /// Load and validate: it must be a CMYK output profile.
    pub fn load(path: &Path) -> Result<Self, ColorError> {
        let icc = IccProfile::load(path)?;
        let mut r = Self::from_icc(icc)?;
        r.path = path.to_path_buf();
        Ok(r)
    }

    pub fn from_icc(icc: IccProfile) -> Result<Self, ColorError> {
        if icc.is_cmyk_link() {
            return Err(ColorError::Profile(format!(
                "“{}” is a device link; the reference must be a CMYK output profile such as ISO Coated v2 (ECI)",
                icc.name
            )));
        }
        if !icc.is_cmyk_output() {
            return Err(ColorError::Profile(format!(
                "“{}” is not a CMYK output profile; the reference must be one, such as ISO Coated v2 (ECI)",
                icc.name
            )));
        }
        Ok(Self {
            path: PathBuf::new(),
            icc: Arc::new(icc),
        })
    }

    /// The installed reference a package's device link was made for (its
    /// normalization space, e.g. "ISO Coated v2 (ECI)"), searched in `dirs`
    /// in order and one level of their subfolders. Files whose name already
    /// matches are tried first; the rest are matched by their description.
    /// `None` when the link names no space or nothing installed matches.
    ///
    /// Reference profiles are third-party files (the ECI's ISO Coated v2 is
    /// one), so OpenDTF finds them where the system or other software
    /// installed them rather than shipping them.
    pub fn find_for(link: &DeviceLink, dirs: &[PathBuf]) -> Option<Self> {
        let want = norm_name(link.normalization.as_deref()?);
        let mut files = Vec::new();
        for d in dirs {
            for p in sorted_entries(d) {
                if p.is_dir() {
                    files.extend(sorted_entries(&p).into_iter().filter(|f| is_icc_file(f)));
                } else if is_icc_file(&p) {
                    files.push(p);
                }
            }
        }
        let by_name = |f: &PathBuf| {
            f.file_stem()
                .is_some_and(|s| norm_name(&s.to_string_lossy()).contains(&want))
        };
        let (named, rest): (Vec<_>, Vec<_>) = files.into_iter().partition(by_name);
        named
            .into_iter()
            .chain(rest)
            // Skip anything far bigger than a CMYK output profile (a few MB).
            .filter(|f| std::fs::metadata(f).is_ok_and(|m| m.len() <= 16 << 20))
            .filter_map(|f| Self::load(&f).ok())
            .find(|r| link.accepts(r))
    }
}

/// Lowercase ASCII letters and digits only (how link and profile names are
/// compared).
fn norm_name(t: &str) -> String {
    t.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn sorted_entries(d: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(d)
        .map(|rd| rd.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

fn is_icc_file(p: &Path) -> bool {
    p.is_file()
        && p.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("icc") || e.eq_ignore_ascii_case("icm"))
}

/// Where ICC profiles are installed on this system, most specific first:
/// the user's folders, then the system's, then Adobe's shared folder (which
/// holds ISO Coated v2 when Adobe software installed it).
pub fn system_profile_dirs() -> Vec<PathBuf> {
    let var = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let home = var(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let mut d = Vec::new();
    if cfg!(target_os = "macos") {
        if let Some(h) = &home {
            d.push(h.join("Library/ColorSync/Profiles"));
        }
        d.push("/Library/ColorSync/Profiles".into());
        d.push("/Library/Application Support/Adobe/Color/Profiles".into());
        d.push("/System/Library/ColorSync/Profiles".into());
    } else if cfg!(windows) {
        let win = var("SystemRoot")
            .or_else(|| var("WINDIR"))
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        d.push(win.join(r"System32\spool\drivers\color"));
        if let Some(cf) = var("CommonProgramFiles") {
            d.push(cf.join(r"Adobe\Color\Profiles"));
        }
    } else {
        if let Some(x) =
            var("XDG_DATA_HOME").or_else(|| home.as_ref().map(|h| h.join(".local/share")))
        {
            d.push(x.join("icc"));
        }
        if let Some(h) = &home {
            d.push(h.join(".color/icc"));
        }
        d.push("/usr/local/share/color/icc".into());
        d.push("/usr/share/color/icc".into());
        d.push("/var/lib/color/icc".into());
    }
    d
}

/// How RGB artwork reaches the printer's CMYK.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum ColorChain {
    /// Source RGB → printer profile (with [`ColorOptions::intent`]).
    #[default]
    Direct,
    /// Like Colorbox: source RGB → reference CMYK (with `variant`) → the
    /// package's device link → printer CMYK. Without a usable link, reference
    /// CMYK → printer goes through the PCS (with `variant` again).
    Reference {
        profile: ReferenceProfile,
        variant: Intent,
    },
}

/// What a [`ColorChain`] resolves to for a given printer profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Direct,
    /// RGB → reference → device link → printer.
    Link,
    /// RGB → reference → PCS → printer (no usable device link).
    ViaPcs,
}

// ── the color-managed separation ─────────────────────────────────────

/// Color-management settings for a job. Present = use ICC; absent = the
/// built-in conversion.
#[derive(Debug, Clone, PartialEq)]
pub struct ColorOptions {
    pub printer: Arc<PrinterProfile>,
    pub source: SourceProfile,
    /// The artwork's own embedded profile (used with [`SourceProfile::Embedded`]).
    pub embedded: Option<Arc<IccProfile>>,
    pub intent: Intent,
    pub black_point_compensation: bool,
    /// Apply the package's linearisation curves and clips.
    pub calibration: bool,
    /// Apply the package's total ink limit.
    pub ink_limit: bool,
    /// Direct, or through a CMYK reference and the package's device link.
    pub chain: ColorChain,
}

impl ColorOptions {
    pub fn new(printer: Arc<PrinterProfile>) -> Self {
        Self {
            printer,
            source: SourceProfile::Embedded,
            embedded: None,
            intent: Intent::Perceptual,
            black_point_compensation: true,
            calibration: true,
            ink_limit: true,
            chain: ColorChain::Direct,
        }
    }

    /// The route the chain takes with this printer profile.
    pub fn route(&self) -> Route {
        match &self.chain {
            ColorChain::Direct => Route::Direct,
            ColorChain::Reference { profile, .. } => match &self.printer.device_link {
                Some(l) if l.accepts(profile) => Route::Link,
                _ => Route::ViaPcs,
            },
        }
    }

    /// A human-readable line about the route, for the CLI and the UI.
    pub fn route_note(&self) -> String {
        match (&self.chain, self.route()) {
            (ColorChain::Reference { profile, .. }, Route::Link) => format!(
                "RGB → {} → device link “{}” → printer",
                profile.icc.name,
                self.printer
                    .device_link
                    .as_ref()
                    .map_or("", |l| l.name.as_str())
            ),
            (ColorChain::Reference { profile, .. }, _) => match &self.printer.device_link {
                Some(l) => format!(
                    "RGB → {} → PCS → printer: the package's device link is for {}, not this reference",
                    profile.icc.name,
                    l.normalization.as_deref().unwrap_or("another space")
                ),
                None => format!(
                    "RGB → {} → PCS → printer: the printer profile has no device link",
                    profile.icc.name
                ),
            },
            _ => "RGB → printer profile".into(),
        }
    }

    /// The source profile actually used.
    pub fn source_profile(&self) -> Arc<IccProfile> {
        match &self.source {
            SourceProfile::Embedded => self
                .embedded
                .clone()
                .filter(|p| p.is_rgb())
                .unwrap_or_else(|| Builtin::Srgb.profile()),
            SourceProfile::Srgb => Builtin::Srgb.profile(),
            SourceProfile::AdobeRgb => Builtin::AdobeRgb.profile(),
            SourceProfile::DisplayP3 => Builtin::DisplayP3.profile(),
            SourceProfile::File(p) => p.clone(),
        }
    }

    fn calibration(&self) -> Option<&Calibration> {
        self.printer.calibration.as_ref()
    }

    /// Total ink limit as a fraction (1.8 = 180 %), if it applies.
    pub fn total_limit(&self) -> Option<f32> {
        self.ink_limit
            .then(|| self.calibration().and_then(|c| c.total_ink_limit))
            .flatten()
            .map(|p| p / 100.0)
    }

    /// Device values (profile output, C M Y K order as lcms gives them, 16-bit)
    /// → raw ink fractions K C M Y.
    #[inline]
    fn ink(&self, cal: Option<&Calibration>, lin: [u16; 4], limit: Option<f32>) -> [f32; 4] {
        let f = |v: u16| v as f32 / 65535.0;
        let mut v = [f(lin[3]), f(lin[0]), f(lin[1]), f(lin[2])];
        if let Some(cal) = cal {
            for (i, x) in v.iter_mut().enumerate() {
                *x = cal.apply(i, *x);
            }
        }
        if let Some(limit) = limit {
            let total: f32 = v.iter().sum();
            if total > limit {
                let s = limit / total;
                v.iter_mut().for_each(|x| *x *= s);
            }
        }
        v
    }

    /// Separate an RGBA image into K C M Y planes. Fully transparent pixels
    /// get no ink (like the built-in conversion).
    pub fn separate(&self, img: &RgbaImage) -> Result<Cmyk, ColorError> {
        let sep = self.row_separator(img.width() as usize)?;
        Ok(crate::par::separate(img, sep))
    }

    /// [`Self::separate`] for whole rows of RGBA pixels (`w` wide) into the
    /// matching K C M Y bytes, row by row (left untouched where the pixel is
    /// fully transparent). The transform has no cache, so the separator is
    /// shared by threads safely and row bands give the same bytes.
    pub(crate) fn row_separator(
        &self,
        w: usize,
    ) -> Result<impl crate::par::SeparateRows + '_, ColorError> {
        let xf = separation_transform(self)?;
        let cal = self.calibration.then(|| self.calibration()).flatten();
        let limit = self.total_limit();
        let to = |f: f32| (f * 255.0).round().clamp(0.0, 255.0) as u8;
        Ok(move |src: &[u8], [ok, oc, om, oy]: [&mut [u8]; 4]| {
            let mut rgb = Vec::with_capacity(w);
            let mut dev = vec![[0u16; 4]; w];
            for (r, row) in src.chunks(w * 4).enumerate() {
                rgb.clear();
                rgb.extend(row.as_chunks::<4>().0.iter().map(|p| [p[0], p[1], p[2]]));
                xf.transform_pixels(&rgb, &mut dev);
                for x in 0..w {
                    if row[x * 4 + 3] == 0 {
                        continue;
                    }
                    let [k, c, m, yy] = self.ink(cal, dev[x], limit);
                    let i = r * w + x;
                    ok[i] = to(k);
                    oc[i] = to(c);
                    om[i] = to(m);
                    oy[i] = to(yy);
                }
            }
        })
    }

    /// Calibrate the white plane in place (the package's White curve), when
    /// calibration is on.
    pub fn calibrate_white(&self, white: &mut Plane) {
        if let Some(cal) = self.calibration.then(|| self.calibration()).flatten() {
            let lut: Vec<u8> = (0..=255u16)
                .map(|v| (cal.apply(4, v as f32 / 255.0) * 255.0).round() as u8)
                .collect();
            white.data.iter_mut().for_each(|v| *v = lut[*v as usize]);
        }
    }

    /// Ink fractions K C M Y for one sRGB-encoded color in the source space
    /// (after calibration and ink limit). For tests and the UI.
    pub fn ink_for(&self, rgb: [u8; 3]) -> Result<[f32; 4], ColorError> {
        let xf = separation_transform(self)?;
        let mut dev = [[0u16; 4]];
        xf.transform_pixels(&[rgb], &mut dev);
        let cal = self.calibration.then(|| self.calibration()).flatten();
        Ok(self.ink(cal, dev[0], self.total_limit()))
    }

    /// Soft proof: what the printer will produce, as sRGB for the screen.
    ///
    /// Each pixel goes through the full separation (including calibration and
    /// ink limit), the raw ink is mapped back through the package's curves to
    /// the profile's device space, and the printer profile converts that to
    /// sRGB (relative colorimetric: the film/white base shows as screen
    /// white). With calibration switched off this shows the heavier, raw
    /// result. Alpha is kept.
    pub fn proof(&self, img: &RgbaImage) -> Result<RgbaImage, ColorError> {
        let sep = separation_transform(self)?;
        let back = proof_transform(&self.printer.icc)?;
        let cal_apply = self.calibration.then(|| self.calibration()).flatten();
        let cal_any = self.calibration();
        let limit = self.total_limit();
        let (w, h) = (img.width() as usize, img.height() as usize);
        let mut out = img.clone();
        let mut rgb = Vec::with_capacity(w);
        let mut dev = vec![[0u16; 4]; w];
        let mut screen = vec![[0u8; 3]; w];
        for y in 0..h {
            let row = &img.as_raw()[y * w * 4..(y + 1) * w * 4];
            rgb.clear();
            rgb.extend(row.as_chunks::<4>().0.iter().map(|p| [p[0], p[1], p[2]]));
            sep.transform_pixels(&rgb, &mut dev);
            for d in dev.iter_mut() {
                let ink = self.ink(cal_apply, *d, limit);
                // Back to the profile's device space (K C M Y → C M Y K).
                let lin: [f32; 4] = std::array::from_fn(|i| match cal_any {
                    Some(c) => c.unapply(i, ink[i]),
                    None => ink[i],
                });
                let q = |v: f32| (v.clamp(0.0, 1.0) * 65535.0).round() as u16;
                *d = [q(lin[1]), q(lin[2]), q(lin[3]), q(lin[0])];
            }
            back.transform_pixels(&dev, &mut screen);
            let dst = &mut out.as_mut()[y * w * 4..(y + 1) * w * 4];
            for (px, s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(&screen) {
                px[..3].copy_from_slice(s);
            }
        }
        Ok(out)
    }
}

// ── transform cache ───────────────────────────────────────────────────

type SepXf = Transform<[u8; 3], [u16; 4], GlobalContext, DisallowCache>;
type ProofXf = Transform<[u16; 4], [u8; 3], GlobalContext, DisallowCache>;
/// (source, printer, reference or 0, device link or 0, intent, black point
/// compensation). The two middle ids are 0 for the direct chain.
type SepKey = (u64, u64, u64, u64, Intent, bool);

/// Entries kept before the cache is flushed (a handful of profile/intent
/// combinations in practice).
const CACHE_MAX: usize = 32;

fn separation_transform(o: &ColorOptions) -> Result<Arc<SepXf>, ColorError> {
    static CACHE: OnceLock<Mutex<HashMap<SepKey, Arc<SepXf>>>> = OnceLock::new();
    let src = o.source_profile();
    let route = o.route();
    let (reference, intent) = match &o.chain {
        ColorChain::Direct => (None, o.intent),
        ColorChain::Reference { profile, variant } => (Some(&profile.icc), *variant),
    };
    let link = match route {
        Route::Link => o.printer.device_link.as_ref().map(|l| &l.icc),
        _ => None,
    };
    let key = (
        src.id,
        o.printer.icc.id,
        reference.map_or(0, |r| r.id),
        link.map_or(0, |l| l.id),
        intent,
        o.black_point_compensation,
    );
    let cache = CACHE.get_or_init(Default::default);
    if let Some(x) = cache.lock().unwrap().get(&key) {
        return Ok(x.clone());
    }
    let flags = if o.black_point_compensation {
        Flags::NO_CACHE | Flags::BLACKPOINT_COMPENSATION
    } else {
        Flags::NO_CACHE
    };
    let ctx = GlobalContext::new();
    let xf = match (reference, link) {
        (None, _) => SepXf::new_flags_context(
            ctx,
            &src.open(),
            PixelFormat::RGB_8,
            &o.printer.icc.open(),
            PixelFormat::CMYK_16,
            intent.lcms(),
            flags,
        ),
        // One multi-profile transform: lcms uses the reference as an output
        // profile (PCS → CMYK), then the link (CMYK → CMYK).
        (Some(r), Some(l)) => {
            let (s, r, l) = (src.open(), r.open(), l.open());
            SepXf::new_multiprofile_context(
                ctx,
                &[&s, &r, &l],
                PixelFormat::RGB_8,
                PixelFormat::CMYK_16,
                intent.lcms(),
                flags,
            )
        }
        // Without a link: the reference twice (as output, then as input
        // back to the PCS), then the printer profile as output.
        (Some(r), None) => {
            let (s, r, p) = (src.open(), r.open(), o.printer.icc.open());
            SepXf::new_multiprofile_context(
                ctx,
                &[&s, &r, &r, &p],
                PixelFormat::RGB_8,
                PixelFormat::CMYK_16,
                intent.lcms(),
                flags,
            )
        }
    }
    .map_err(|e| ColorError::Profile(format!("can't build the transform: {e}")))?;
    let xf = Arc::new(xf);
    let mut m = cache.lock().unwrap();
    if m.len() >= CACHE_MAX {
        m.clear();
    }
    m.insert(key, xf.clone());
    Ok(xf)
}

/// CIELab (D50, relative colorimetric) of raw inks K C M Y (0..=1, after the
/// package's calibration, as [`ColorOptions::separate`] produces them) on
/// this printer: the inks go back through the calibration curves to the
/// profile's device values, then through the printer profile. For measuring
/// how close two separations print (ΔE), as the proof does for the screen.
pub fn ink_to_lab(
    printer: &PrinterProfile,
    inks: &[[f32; 4]],
) -> Result<Vec<[f64; 3]>, ColorError> {
    let d50 = CIExyY {
        x: 0.3457,
        y: 0.3585,
        Y: 1.0,
    };
    let lab = Profile::new_lab4_context(GlobalContext::new(), &d50)
        .map_err(|e| ColorError::Profile(format!("can't make a Lab profile: {e}")))?;
    let xf: Transform<[u16; 4], [f64; 3], GlobalContext, DisallowCache> =
        Transform::new_flags_context(
            GlobalContext::new(),
            &printer.icc.open(),
            PixelFormat::CMYK_16,
            &lab,
            PixelFormat::Lab_DBL,
            lcms2::Intent::RelativeColorimetric,
            Flags::NO_CACHE,
        )
        .map_err(|e| ColorError::Profile(format!("can't build the Lab transform: {e}")))?;
    let cal = printer.calibration.as_ref();
    let q = |v: f32| (v.clamp(0.0, 1.0) * 65535.0).round() as u16;
    let dev: Vec<[u16; 4]> = inks
        .iter()
        .map(|ink| {
            let lin: [f32; 4] = std::array::from_fn(|i| match cal {
                Some(c) => c.unapply(i, ink[i]),
                None => ink[i],
            });
            [q(lin[1]), q(lin[2]), q(lin[3]), q(lin[0])]
        })
        .collect();
    let mut out = vec![[0.0f64; 3]; dev.len()];
    xf.transform_pixels(&dev, &mut out);
    Ok(out)
}

fn proof_transform(printer: &IccProfile) -> Result<Arc<ProofXf>, ColorError> {
    static CACHE: OnceLock<Mutex<HashMap<u64, Arc<ProofXf>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(x) = cache.lock().unwrap().get(&printer.id) {
        return Ok(x.clone());
    }
    let xf = ProofXf::new_flags_context(
        GlobalContext::new(),
        &printer.open(),
        PixelFormat::CMYK_16,
        &Profile::new_srgb(),
        PixelFormat::RGB_8,
        lcms2::Intent::RelativeColorimetric,
        Flags::NO_CACHE,
    )
    .map_err(|e| ColorError::Profile(format!("can't build the proof transform: {e}")))?;
    let xf = Arc::new(xf);
    let mut m = cache.lock().unwrap();
    if m.len() >= CACHE_MAX {
        m.clear();
    }
    m.insert(printer.id, xf.clone());
    Ok(xf)
}

// ── images with their embedded profile ────────────────────────────────

/// File extensions [`open_image`] reads (lowercase).
pub const IMAGE_EXTENSIONS: &[&str] = &[
    "png",
    "tif",
    "tiff",
    "jpg",
    "jpeg",
    "webp",
    "gif",
    "svg",
    "svgz",
    "pdf",
    #[cfg(feature = "heic")]
    "heic",
    #[cfg(feature = "heic")]
    "heif",
];

/// `path` has an extension [`open_image`] reads.
pub fn is_supported_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .is_some_and(|e| IMAGE_EXTENSIONS.contains(&e.as_str()))
}

fn other_err(msg: impl Into<String>) -> image::ImageError {
    image::ImageError::IoError(std::io::Error::other(msg.into()))
}

/// Open an image and return its embedded ICC profile bytes, if any
/// (PNG `iCCP`, JPEG `APP2 ICC_PROFILE`, TIFF tag 34675, WebP `ICCP`,
/// HEIC `colr`). GIF gives its first frame. SVG and PDF (first page) are
/// rasterized at their natural size at [`crate::vector::VECTOR_DPI`]; the
/// app keeps the vector itself (see [`crate::vector`]) to re-rasterize.
pub fn open_image(path: &Path) -> image::ImageResult<(DynamicImage, Option<Vec<u8>>)> {
    if crate::vector::kind_of(path).is_some() {
        let v = crate::vector::VectorArt::open(path)
            .map_err(other_err)?
            .ok_or_else(|| other_err("not a vector file"))?;
        let img = v
            .rasterize(v.raster_width(v.size_mm[0]))
            .map_err(other_err)?;
        return Ok((DynamicImage::ImageRgba8(img), None));
    }
    #[cfg(feature = "heic")]
    if matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("heic" | "heif")
    ) {
        return open_heic(&std::fs::read(path)?);
    }
    let mut dec = ImageReader::open(path)?
        .with_guessed_format()?
        .into_decoder()?;
    let icc = dec.icc_profile().ok().flatten();
    let img = DynamicImage::from_decoder(dec)?;
    Ok((img, icc))
}

/// Decode a HEIC/HEIF file's primary image (pure Rust), with its ICC profile.
#[cfg(feature = "heic")]
pub fn open_heic(bytes: &[u8]) -> image::ImageResult<(DynamicImage, Option<Vec<u8>>)> {
    let d = heic_decoder::decode(bytes).map_err(|e| other_err(format!("HEIC: {e}")))?;
    let icc = d.metadata.icc_profile.clone();
    let rgba = d.to_rgba8().map_err(|e| other_err(format!("HEIC: {e}")))?;
    let mut img = RgbaImage::from_raw(rgba.width as u32, rgba.height as u32, rgba.data)
        .ok_or_else(|| other_err("HEIC: size mismatch"))?;
    if rgba.premultiplied {
        for p in img.pixels_mut() {
            let a = p.0[3] as u32;
            if a > 0 && a < 255 {
                for c in &mut p.0[..3] {
                    *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
    }
    Ok((DynamicImage::ImageRgba8(img), icc))
}

/// Validate embedded profile bytes as an RGB source profile. Anything else
/// (gray, CMYK, broken) is ignored: the image is decoded to RGB(A) and then
/// treated as sRGB.
pub fn embedded_profile(bytes: Vec<u8>) -> Option<Arc<IccProfile>> {
    IccProfile::from_bytes(bytes, "Embedded")
        .ok()
        .filter(|p| p.is_rgb())
        .map(Arc::new)
}

// ── minimal zip reader (stored / deflate), for .pmm packages ──────────

/// Largest member we inflate (the vendor's ICCs are a few MB).
const ZIP_MEMBER_MAX: usize = 64 << 20;

fn le16(d: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(d.get(at..at + 2)?.try_into().ok()?) as usize)
}
fn le32(d: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?) as usize)
}

/// One member of a zip archive, from its central directory (nothing
/// inflated yet).
#[derive(Debug, Clone)]
pub struct ZipMember {
    pub name: String,
    /// Uncompressed size the archive declares (checked again on inflate).
    pub size: usize,
    method: usize,
    csize: usize,
    local: usize,
}

/// The members of a zip archive, without reading any of them.
pub fn zip_members(d: &[u8]) -> Result<Vec<ZipMember>, ColorError> {
    let bad = |m: &str| ColorError::Package(m.to_string());
    let lo = d.len().saturating_sub(22 + 65535);
    let eocd = (lo..=d.len().saturating_sub(22))
        .rev()
        .find(|&i| d[i..].starts_with(b"PK\x05\x06"))
        .ok_or_else(|| bad("not a zip archive (no end of central directory)"))?;
    let n = le16(d, eocd + 10).ok_or_else(|| bad("truncated"))?;
    let mut at = le32(d, eocd + 16).ok_or_else(|| bad("truncated"))?;
    let mut out = Vec::with_capacity(n.min(4096));
    for _ in 0..n {
        let h = |off| le32(d, at + off).ok_or_else(|| bad("truncated central directory"));
        let h16 = |off| le16(d, at + off).ok_or_else(|| bad("truncated central directory"));
        if !d[at.min(d.len())..].starts_with(b"PK\x01\x02") {
            return Err(bad("bad central directory entry"));
        }
        let method = h16(10)?;
        let csize = h(20)?;
        let size = h(24)?;
        let (nl, el, cl) = (h16(28)?, h16(30)?, h16(32)?);
        let local = h(42)?;
        let name = d
            .get(at + 46..at + 46 + nl)
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .ok_or_else(|| bad("truncated name"))?;
        at += 46 + nl + el + cl;
        out.push(ZipMember {
            name,
            size,
            method,
            csize,
            local,
        });
    }
    Ok(out)
}

/// Inflate one member, refusing more than `max` bytes (whatever the
/// archive declares).
pub fn zip_read(d: &[u8], m: &ZipMember, max: usize) -> Result<Vec<u8>, ColorError> {
    let bad = |s: &str| ColorError::Package(s.to_string());
    if m.size > max {
        return Err(bad(&format!("{}: member too large", m.name)));
    }
    let local = m.local;
    if !d[local.min(d.len())..].starts_with(b"PK\x03\x04") {
        return Err(bad("bad local header"));
    }
    let start = local
        + 30
        + le16(d, local + 26).ok_or_else(|| bad("truncated"))?
        + le16(d, local + 28).ok_or_else(|| bad("truncated"))?;
    let body = d
        .get(start..start.saturating_add(m.csize))
        .ok_or_else(|| bad("truncated member"))?;
    match m.method {
        0 if body.len() > max => Err(bad(&format!("{}: member too large", m.name))),
        0 => Ok(body.to_vec()),
        8 => miniz_oxide::inflate::decompress_to_vec_with_limit(body, max)
            .map_err(|e| bad(&format!("{}: inflate failed: {e:?}", m.name))),
        x => Err(bad(&format!("{}: unsupported compression {x}", m.name))),
    }
}

/// All members of a zip archive: (name, bytes).
pub fn unzip(d: &[u8]) -> Result<Vec<(String, Vec<u8>)>, ColorError> {
    zip_members(d)?
        .into_iter()
        .map(|m| Ok((m.name.clone(), zip_read(d, &m, ZIP_MEMBER_MAX)?)))
        .collect()
}

/// Synthetic CMYK profiles made in code, for tests here and in the app
/// (feature `test-support`). No vendor data.
#[cfg(any(test, feature = "test-support"))]
pub mod synthetic {
    use super::*;

    // ── a generic CMYK printer profile, written in code ───────────────
    //
    // ICC v2 output profile (CMYK → Lab), mft2 LUTs. The device model is a
    // plain subtractive one over sRGB with 50 % gray component replacement,
    // so its gamut is about sRGB's and round trips are near-lossless.

    const D50: [f64; 3] = [0.9642, 1.0, 0.8249];

    fn lin(v: f64) -> f64 {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    }
    fn enc(v: f64) -> f64 {
        let v = v.clamp(0.0, 1.0);
        if v <= 0.0031308 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }
    }

    /// Encoded sRGB (0..=1) → CIELab (D50).
    pub fn srgb_to_lab(rgb: [f64; 3]) -> [f64; 3] {
        let [r, g, b] = rgb.map(lin);
        let xyz = [
            0.4360747 * r + 0.3850649 * g + 0.1430804 * b,
            0.2225045 * r + 0.7168786 * g + 0.0606169 * b,
            0.0139322 * r + 0.0971045 * g + 0.7141733 * b,
        ];
        let f = |t: f64| {
            if t > 216.0 / 24389.0 {
                t.cbrt()
            } else {
                (24389.0 / 27.0 * t + 16.0) / 116.0
            }
        };
        let [fx, fy, fz] = [0, 1, 2].map(|i| f(xyz[i] / D50[i]));
        [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
    }

    fn lab_to_srgb(lab: [f64; 3]) -> [f64; 3] {
        let fy = (lab[0] + 16.0) / 116.0;
        let (fx, fz) = (fy + lab[1] / 500.0, fy - lab[2] / 200.0);
        let finv = |t: f64| {
            if t.powi(3) > 216.0 / 24389.0 {
                t.powi(3)
            } else {
                (116.0 * t - 16.0) * 27.0 / 24389.0
            }
        };
        let [x, y, z] = [fx, fy, fz].map(finv);
        let (x, y, z) = (x * D50[0], y * D50[1], z * D50[2]);
        [
            3.1338561 * x - 1.6168667 * y - 0.4906146 * z,
            -0.9787684 * x + 1.9161415 * y + 0.0334540 * z,
            0.0719453 * x - 0.2289914 * y + 1.4052427 * z,
        ]
        .map(enc)
    }

    /// The synthetic device model: `gcr` = share of gray replaced by K,
    /// `chroma` scales a*/b* (below 1: a smaller gamut, like a press profile).
    #[derive(Clone, Copy)]
    struct Model {
        gcr: f64,
        chroma: f64,
    }

    const GENERIC: Model = Model {
        gcr: 0.5,
        chroma: 1.0,
    };

    fn cmyk_to_lab(m: Model, c: [f64; 4]) -> [f64; 3] {
        let k = 1.0 - c[3];
        let [l, a, b] = srgb_to_lab([(1.0 - c[0]) * k, (1.0 - c[1]) * k, (1.0 - c[2]) * k]);
        if m.chroma == 1.0 {
            [l, a, b]
        } else {
            [l, a * m.chroma, b * m.chroma]
        }
    }

    fn lab_to_cmyk(m: Model, lab: [f64; 3]) -> [f64; 4] {
        let lab = if m.chroma == 1.0 {
            lab
        } else {
            [lab[0], lab[1] / m.chroma, lab[2] / m.chroma]
        };
        let rgb = lab_to_srgb(lab);
        let k = m.gcr * (1.0 - rgb[0].max(rgb[1]).max(rgb[2]));
        let ch = |v: f64| (1.0 - v / (1.0 - k)).clamp(0.0, 1.0);
        [ch(rgb[0]), ch(rgb[1]), ch(rgb[2]), k]
    }

    fn mft2(inputs: usize, outputs: usize, grid: usize, f: impl Fn(&[f64]) -> Vec<u16>) -> Vec<u8> {
        let mut t = b"mft2\0\0\0\0".to_vec();
        t.extend([inputs as u8, outputs as u8, grid as u8, 0]);
        for i in 0..9 {
            t.extend(if i % 4 == 0 { 0x10000u32 } else { 0 }.to_be_bytes());
        }
        t.extend(2u16.to_be_bytes());
        t.extend(2u16.to_be_bytes());
        for _ in 0..inputs {
            t.extend([0u8, 0, 0xff, 0xff]);
        }
        let nodes = grid.pow(inputs as u32);
        for n in 0..nodes {
            // Last input varies fastest.
            let mut idx = vec![0usize; inputs];
            let mut r = n;
            for i in (0..inputs).rev() {
                idx[i] = r % grid;
                r /= grid;
            }
            let x: Vec<f64> = idx.iter().map(|&i| i as f64 / (grid - 1) as f64).collect();
            for v in f(&x) {
                t.extend(v.to_be_bytes());
            }
        }
        for _ in 0..outputs {
            t.extend([0u8, 0, 0xff, 0xff]);
        }
        t
    }

    fn desc(name: &str) -> Vec<u8> {
        let mut t = b"desc\0\0\0\0".to_vec();
        t.extend((name.len() as u32 + 1).to_be_bytes());
        t.extend(name.as_bytes());
        t.push(0);
        t.extend([0u8; 8]); // unicode language + count
        t.extend([0u8; 3]); // scriptcode code + count
        t.extend([0u8; 67]);
        t
    }

    fn s15(v: f64) -> [u8; 4] {
        ((v * 65536.0).round() as i32).to_be_bytes()
    }

    /// A generic CMYK output profile (ICC v2), built byte by byte.
    pub fn generic_cmyk_icc() -> Vec<u8> {
        cmyk_icc("Generic test CMYK", GENERIC)
    }

    /// A second synthetic CMYK output profile standing in for a press
    /// reference such as ISO Coated v2: smaller gamut, heavier black.
    pub fn reference_cmyk_icc() -> Vec<u8> {
        cmyk_icc(
            "Ref test CMYK",
            Model {
                gcr: 0.9,
                chroma: 0.7,
            },
        )
    }

    fn cmyk_icc(name: &str, model: Model) -> Vec<u8> {
        let q = |v: f64| (v.clamp(0.0, 1.0) * 65535.0).round() as u16;
        // v2 16-bit Lab: L 0..100 → 0..0xFF00, a/b −128..127 → 0..0xFF00.
        let lab16 = |l: [f64; 3]| {
            vec![
                (l[0] / 100.0 * 65280.0).round().clamp(0.0, 65535.0) as u16,
                ((l[1] + 128.0) * 256.0).round().clamp(0.0, 65535.0) as u16,
                ((l[2] + 128.0) * 256.0).round().clamp(0.0, 65535.0) as u16,
            ]
        };
        let a2b = mft2(4, 3, 9, |x| {
            lab16(cmyk_to_lab(model, [x[0], x[1], x[2], x[3]]))
        });
        let b2a = mft2(3, 4, 33, |x| {
            let v = x.iter().map(|v| v * 65535.0).collect::<Vec<_>>();
            let lab = [
                v[0] * 100.0 / 65280.0,
                v[1] / 256.0 - 128.0,
                v[2] / 256.0 - 128.0,
            ];
            lab_to_cmyk(model, lab).iter().map(|&c| q(c)).collect()
        });
        let mut wtpt = b"XYZ \0\0\0\0".to_vec();
        D50.iter().for_each(|&v| wtpt.extend(s15(v)));
        let tags: [(&[u8; 4], Vec<u8>); 4] = [
            (b"desc", desc(name)),
            (b"wtpt", wtpt),
            (b"A2B0", a2b),
            (b"B2A0", b2a),
        ];
        let mut body = Vec::new();
        let mut table = (tags.len() as u32).to_be_bytes().to_vec();
        let mut off = 128 + 4 + 12 * tags.len();
        for (sig, data) in &tags {
            table.extend(*sig);
            table.extend((off as u32).to_be_bytes());
            table.extend((data.len() as u32).to_be_bytes());
            body.extend(data);
            while body.len() % 4 != 0 {
                body.push(0);
            }
            off = 128 + 4 + 12 * tags.len() + body.len();
        }
        let mut h = vec![0u8; 128];
        let size = (128 + table.len() + body.len()) as u32;
        h[0..4].copy_from_slice(&size.to_be_bytes());
        h[8..12].copy_from_slice(&0x0210_0000u32.to_be_bytes());
        h[12..16].copy_from_slice(b"prtr");
        h[16..20].copy_from_slice(b"CMYK");
        h[20..24].copy_from_slice(b"Lab ");
        h[36..40].copy_from_slice(b"acsp");
        for (i, v) in D50.iter().enumerate() {
            h[68 + 4 * i..72 + 4 * i].copy_from_slice(&s15(*v));
        }
        [h, table, body].concat()
    }

    pub fn generic_printer() -> PrinterProfile {
        let icc = IccProfile::from_bytes(generic_cmyk_icc(), "generic").unwrap();
        PrinterProfile::from_parts(icc, None).unwrap()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::synthetic::*;
    use super::*;
    use image::Rgba;

    fn delta_e(a: [f64; 3], b: [f64; 3]) -> f64 {
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
    }

    #[test]
    fn generic_profile_is_a_cmyk_printer_profile() {
        let p = generic_printer();
        assert_eq!(p.name, "Generic test CMYK");
        assert!(p.icc.cmyk_output && !p.icc.is_rgb());
        // An RGB profile is refused as a printer profile.
        let srgb = (*Builtin::Srgb.profile()).clone();
        assert!(PrinterProfile::from_parts(srgb, None).is_err());
    }

    #[test]
    fn srgb_to_generic_cmyk_round_trip() {
        let mut o = ColorOptions::new(Arc::new(generic_printer()));
        o.intent = Intent::RelativeColorimetric;
        // Pure red → M + Y, no C, no K.
        let [k, c, m, y] = o.ink_for([255, 0, 0]).unwrap();
        assert!(
            m > 0.9 && y > 0.9 && c < 0.05 && k < 0.05,
            "red {k} {c} {m} {y}"
        );
        // Mid gray → balanced CMY plus K.
        let [k, c, m, y] = o.ink_for([128, 128, 128]).unwrap();
        assert!(
            (c - m).abs() < 0.03 && (m - y).abs() < 0.03 && k > 0.1,
            "gray {k} {c} {m} {y}"
        );
        // White → no ink.
        assert_eq!(
            o.ink_for([255, 255, 255])
                .unwrap()
                .map(|v| (v * 100.0) as u32),
            [0; 4]
        );

        // sRGB → CMYK → Lab → sRGB comes back close.
        let colors: Vec<[u8; 3]> = vec![
            [200, 60, 40],
            [40, 140, 200],
            [90, 180, 70],
            [128, 128, 128],
            [230, 200, 150],
            [60, 40, 90],
            [250, 220, 40],
        ];
        let img = RgbaImage::from_fn(colors.len() as u32, 1, |x, _| {
            let [r, g, b] = colors[x as usize];
            Rgba([r, g, b, 255])
        });
        let back = o.proof(&img).unwrap();
        for (i, c) in colors.iter().enumerate() {
            let p = back.get_pixel(i as u32, 0).0;
            let f = |v: [u8; 3]| srgb_to_lab(v.map(|x| x as f64 / 255.0));
            let de = delta_e(f(*c), f([p[0], p[1], p[2]]));
            assert!(de < 3.0, "{c:?} → {p:?}: ΔE {de:.2}");
            assert_eq!(p[3], 255);
        }
    }

    #[test]
    fn intents_and_bpc_build_and_are_cached() {
        let p = Arc::new(generic_printer());
        for intent in Intent::ALL {
            for bpc in [false, true] {
                let mut o = ColorOptions::new(p.clone());
                o.intent = intent;
                o.black_point_compensation = bpc;
                let a = separation_transform(&o).unwrap();
                let b = separation_transform(&o).unwrap();
                assert!(
                    Arc::ptr_eq(&a, &b),
                    "cached per (source, output, intent, bpc)"
                );
                let ink = o.ink_for([0, 0, 0]).unwrap();
                assert!(ink.iter().sum::<f32>() > 1.0, "{intent:?}: black is inked");
            }
        }
    }

    #[test]
    fn source_profiles_change_the_separation() {
        let mut o = ColorOptions::new(Arc::new(generic_printer()));
        o.intent = Intent::RelativeColorimetric;
        let green = [60, 200, 60];
        o.source = SourceProfile::Srgb;
        let srgb = o.ink_for(green).unwrap();
        o.source = SourceProfile::AdobeRgb;
        let adobe = o.ink_for(green).unwrap();
        o.source = SourceProfile::DisplayP3;
        let p3 = o.ink_for(green).unwrap();
        assert!(srgb != adobe && srgb != p3 && adobe != p3);
        // Embedded without a profile = sRGB.
        o.source = SourceProfile::Embedded;
        assert_eq!(o.ink_for(green).unwrap(), srgb);
        o.embedded = Some(Builtin::AdobeRgb.profile());
        assert_eq!(o.ink_for(green).unwrap(), adobe);
    }

    #[test]
    fn embedded_profile_is_extracted_from_a_png() {
        use image::ImageEncoder;
        let adobe = Builtin::AdobeRgb.profile().bytes().to_vec();
        let img = RgbaImage::from_pixel(4, 4, Rgba([10, 200, 30, 255]));
        let mut png = Vec::new();
        let mut enc = image::codecs::png::PngEncoder::new(&mut png);
        enc.set_icc_profile(adobe.clone()).unwrap();
        enc.write_image(img.as_raw(), 4, 4, image::ExtendedColorType::Rgba8)
            .unwrap();
        let path = std::env::temp_dir().join(format!("opendtf-iccp-{}.png", std::process::id()));
        std::fs::write(&path, &png).unwrap();
        let (decoded, icc) = open_image(&path).unwrap();
        std::fs::remove_file(&path).ok();
        assert_eq!(decoded.to_rgba8(), img);
        let icc = icc.expect("iCCP chunk read back");
        assert_eq!(icc, adobe);
        let p = embedded_profile(icc).expect("valid RGB profile");
        assert!(p.is_rgb());
        // No profile: None. Garbage: ignored.
        let plain = std::env::temp_dir().join(format!("opendtf-plain-{}.png", std::process::id()));
        img.save(&plain).unwrap();
        assert!(open_image(&plain).unwrap().1.is_none());
        std::fs::remove_file(&plain).ok();
        assert!(embedded_profile(b"not a profile".to_vec()).is_none());
    }

    const SYNTH_XML: &str = r#"<?xml version="1.0" encoding="utf-8" ?>
<PrinterCalibration>
  <Media Type="Frontlit">Test film</Media>
  <Mode>Test-mode</Mode>
  <Linearization Version="1">
    <Settings><TotalInkLimit>150</TotalInkLimit></Settings>
    <ColorSet>
      <Color Name="Black"><InkSet><Ink Name="Black"><Clip>80</Clip>
        <ResultCurve><Node X="0" Y="0" Corner="true"/><Node X="1" Y="0.5" Corner="true"/></ResultCurve>
      </Ink></InkSet></Color>
      <Color Name="Cyan"><InkSet><Ink Name="Cyan"><Clip>100</Clip>
        <ResultCurve><Node X="0" Y="0"/><Node X="0.5" Y="0.25"/><Node X="1" Y="1"/></ResultCurve>
      </Ink></InkSet></Color>
    </ColorSet>
  </Linearization>
  <SpotBlackStart>20</SpotBlackStart>
  <Profiles><Profile Name="Perceptual"><PrinterICC>printer.icc</PrinterICC></Profile></Profiles>
</PrinterCalibration>"#;

    #[test]
    fn calibration_xml_parses() {
        let c = Calibration::parse(SYNTH_XML).unwrap();
        assert_eq!(c.media.as_deref(), Some("Test film"));
        assert_eq!(c.total_ink_limit, Some(150.0));
        assert_eq!(c.black_start, Some(20.0));
        assert_eq!(c.clip[0], 0.8);
        assert!((c.apply(0, 1.0) - 0.5).abs() < 1e-6);
        assert!((c.apply(1, 0.5) - 0.25).abs() < 1e-6);
        assert!((c.apply(1, 0.75) - 0.625).abs() < 1e-6);
        assert!((c.unapply(1, 0.625) - 0.75).abs() < 1e-4);
        // No curve: identity (M, Y, W here).
        assert_eq!(c.apply(2, 0.3), 0.3);
        assert!(Calibration::parse("<Other/>").is_err());
        assert!(Calibration::parse("<PrinterCalibration/>").is_err());
    }

    /// A stored (uncompressed) zip, enough to stand in for a .pmm package.
    fn zip_stored(files: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut out, mut cd) = (Vec::new(), Vec::new());
        for (name, data) in files {
            let off = out.len() as u32;
            out.extend(b"PK\x03\x04");
            out.extend([20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            out.extend((data.len() as u32).to_le_bytes());
            out.extend((data.len() as u32).to_le_bytes());
            out.extend((name.len() as u16).to_le_bytes());
            out.extend([0, 0]);
            out.extend(name.as_bytes());
            out.extend(*data);
            cd.extend(b"PK\x01\x02");
            cd.extend([20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            cd.extend((data.len() as u32).to_le_bytes());
            cd.extend((data.len() as u32).to_le_bytes());
            cd.extend((name.len() as u16).to_le_bytes());
            cd.extend([0u8; 12]);
            cd.extend(off.to_le_bytes());
            cd.extend(name.as_bytes());
        }
        let cd_off = out.len() as u32;
        let n = files.len() as u16;
        out.extend(&cd);
        out.extend(b"PK\x05\x06\0\0\0\0");
        out.extend(n.to_le_bytes());
        out.extend(n.to_le_bytes());
        out.extend((cd.len() as u32).to_le_bytes());
        out.extend(cd_off.to_le_bytes());
        out.extend([0, 0]);
        out
    }

    #[test]
    fn package_loads_with_calibration() {
        let icc = generic_cmyk_icc();
        let zip = zip_stored(&[
            ("PrinterCalibration.xml", SYNTH_XML.as_bytes()),
            ("printer.icc", &icc),
        ]);
        let path = std::env::temp_dir().join(format!("opendtf-test-{}.pmm", std::process::id()));
        std::fs::write(&path, zip).unwrap();
        let p = PrinterProfile::load(&path);
        std::fs::remove_file(&path).ok();
        let p = Arc::new(p.unwrap());
        assert_eq!(p.name, "Generic test CMYK · Test film");
        assert!(p.calibration.is_some());

        let mut o = ColorOptions::new(p);
        o.intent = Intent::RelativeColorimetric;
        let black = o.ink_for([0, 0, 0]).unwrap();
        assert!(black[0] <= 0.5 + 1e-6, "K curve tops out at 0.5: {black:?}");
        assert!(
            black.iter().sum::<f32>() <= 1.5 + 1e-4,
            "TAC 150 %: {black:?}"
        );
        // Calibration and ink limit switch off independently.
        let cal_gray = o.ink_for([128, 128, 128]).unwrap();
        o.calibration = false;
        let raw_gray = o.ink_for([128, 128, 128]).unwrap();
        // Cyan's curve is 0.5 → 0.25 (below the knee), K's is halved.
        assert!(
            cal_gray[1] < raw_gray[1] && cal_gray[0] < raw_gray[0],
            "{cal_gray:?} {raw_gray:?}"
        );
        assert!(o.ink_for([0, 0, 0]).unwrap().iter().sum::<f32>() <= 1.5 + 1e-4);
        o.ink_limit = false;
        let raw = o.ink_for([0, 0, 0]).unwrap();
        assert!(raw.iter().sum::<f32>() > 1.5 && raw[0] > 0.45, "{raw:?}");

        // White curve absent: white plane untouched.
        let mut w = Plane::new(2, 1);
        w.data = vec![0, 200];
        o.calibration = true;
        o.calibrate_white(&mut w);
        assert_eq!(w.data, vec![0, 200]);
    }

    #[test]
    fn a_bare_icc_loads_as_printer_profile() {
        let path = std::env::temp_dir().join(format!("opendtf-test-{}.icc", std::process::id()));
        std::fs::write(&path, generic_cmyk_icc()).unwrap();
        let p = PrinterProfile::load(&path);
        std::fs::remove_file(&path).ok();
        let p = p.unwrap();
        assert!(p.calibration.is_none());
        assert_eq!(p.path, path);
    }

    /// Your printer's profile package, named by `OPENDTF_PMM` (never in the repo).
    #[test]
    fn vendor_package_gives_plausible_ink() {
        let Some(pmm) = std::env::var_os("OPENDTF_PMM") else {
            eprintln!("skipped: set OPENDTF_PMM to a printer profile package");
            return;
        };
        let path = Path::new(&pmm);
        if !path.exists() {
            eprintln!("skipped: {} not present", path.display());
            return;
        }
        let p = Arc::new(PrinterProfile::load(path).unwrap());
        let cal = p.calibration.clone().expect("package has calibration");
        let limit = cal.total_ink_limit.expect("total ink limit") / 100.0;
        for intent in Intent::ALL {
            let mut o = ColorOptions::new(p.clone());
            o.intent = intent;
            // Pure red: mostly M + Y.
            let [k, c, m, y] = o.ink_for([255, 0, 0]).unwrap();
            assert!(
                m > 0.2 && y > 0.2 && c < 0.05 && k < 0.05,
                "{intent:?} red {k} {c} {m} {y}"
            );
            // Mid gray: balanced C/M/Y, and the proof is neutral.
            let [_, c, m, y] = o.ink_for([128, 128, 128]).unwrap();
            assert!(
                (c - m).abs() < 0.05 && (m - y).abs() < 0.05 && (c - y).abs() < 0.05,
                "{intent:?} gray C{c} M{m} Y{y}"
            );
            let gray = RgbaImage::from_pixel(1, 1, Rgba([128, 128, 128, 255]));
            let g = o.proof(&gray).unwrap().get_pixel(0, 0).0;
            let lab = srgb_to_lab([g[0], g[1], g[2]].map(|v| v as f64 / 255.0));
            assert!(
                lab[1].abs() < 4.0 && lab[2].abs() < 4.0,
                "{intent:?} gray proof {g:?}"
            );
            // No channel above its clip, no pixel above the total ink limit.
            for r in (0..=255).step_by(51) {
                for gg in (0..=255).step_by(51) {
                    for b in (0..=255).step_by(51) {
                        let ink = o.ink_for([r as u8, gg as u8, b as u8]).unwrap();
                        for (i, v) in ink.iter().enumerate() {
                            assert!(*v <= cal.clip[i] + 1e-6, "{intent:?} {i}: {v}");
                        }
                        let sum: f32 = ink.iter().sum();
                        assert!(sum <= limit + 1e-4, "{intent:?} {r},{gg},{b}: {sum}");
                    }
                }
            }
        }
    }

    // ── reference chain ───────────────────────────────────────────────

    fn reference() -> ReferenceProfile {
        ReferenceProfile::from_icc(IccProfile::from_bytes(reference_cmyk_icc(), "ref").unwrap())
            .unwrap()
    }

    /// A CMYK → CMYK device link made with lcms from `from` → `to`.
    fn link_icc(from: &[u8], to: &[u8]) -> Vec<u8> {
        let (a, b) = (
            Profile::new_icc(from).unwrap(),
            Profile::new_icc(to).unwrap(),
        );
        let t: Transform<[u16; 4], [u16; 4]> = Transform::new(
            &a,
            PixelFormat::CMYK_16,
            &b,
            PixelFormat::CMYK_16,
            lcms2::Intent::RelativeColorimetric,
        )
        .unwrap();
        Profile::new_device_link(&t, 2.4, Flags::default())
            .unwrap()
            .icc()
            .unwrap()
    }

    fn tunings(normalization: &str, link: &str) -> String {
        SYNTH_XML.replace(
            "<Profiles>",
            &format!(
                "<Tunings><Tuning ID=\"Perceptual\"><Normalization Space=\"CMYK\">{normalization}</Normalization><DeviceLink>{link}</DeviceLink></Tuning></Tunings><Profiles>"
            ),
        )
    }

    /// A package with the generic printer, calibration and a device link
    /// made from `link` (whose input is named `normalization`).
    fn package_with_link(normalization: &str, link: &[u8]) -> PrinterProfile {
        let xml = tunings(normalization, "link.icc");
        let zip = zip_stored(&[
            ("PrinterCalibration.xml", xml.as_bytes()),
            ("printer.icc", &generic_cmyk_icc()),
            ("link.icc", link),
        ]);
        // A counter, not the input, names the file: tests run in parallel and
        // two with same-length names would otherwise share it.
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("opendtf-link-{}-{n}.pmm", std::process::id()));
        std::fs::write(&path, zip).unwrap();
        let p = PrinterProfile::load(&path);
        std::fs::remove_file(&path).ok();
        p.unwrap()
    }

    #[test]
    fn reference_must_be_a_cmyk_output_profile() {
        let r = reference();
        assert_eq!(r.icc.name, "Ref test CMYK");
        let srgb = (*Builtin::Srgb.profile()).clone();
        let e = ReferenceProfile::from_icc(srgb).unwrap_err().to_string();
        assert!(e.contains("not a CMYK output profile"), "{e}");
        let link = link_icc(&reference_cmyk_icc(), &generic_cmyk_icc());
        let link = IccProfile::from_bytes(link, "link").unwrap();
        assert!(link.is_cmyk_link() && !link.is_cmyk_output());
        let e = ReferenceProfile::from_icc(link).unwrap_err().to_string();
        assert!(e.contains("device link"), "{e}");
        assert!(ReferenceProfile::load(Path::new("/nonexistent/ref.icc")).is_err());
    }

    /// The direct chain is exactly the single source → printer transform the
    /// separation always used.
    #[test]
    fn direct_chain_is_unchanged() {
        let o = ColorOptions::new(Arc::new(generic_printer()));
        assert_eq!(o.chain, ColorChain::Direct);
        assert_eq!(o.route(), Route::Direct);
        let plain: Transform<[u8; 3], [u16; 4]> = Transform::new_flags(
            &Builtin::Srgb.profile().open(),
            PixelFormat::RGB_8,
            &Profile::new_icc(&generic_cmyk_icc()).unwrap(),
            PixelFormat::CMYK_16,
            lcms2::Intent::Perceptual,
            Flags::NO_CACHE | Flags::BLACKPOINT_COMPENSATION,
        )
        .unwrap();
        let swatches: Vec<[u8; 3]> = (0..=255u8)
            .step_by(17)
            .flat_map(|r| [[r, 0, 255 - r], [r, r, r], [255 - r, r, 40]])
            .collect();
        let mut want = vec![[0u16; 4]; swatches.len()];
        plain.transform_pixels(&swatches, &mut want);
        for (rgb, dev) in swatches.iter().zip(&want) {
            assert_eq!(o.ink_for(*rgb).unwrap(), o.ink(None, *dev, None), "{rgb:?}");
        }
    }

    #[test]
    fn reference_chain_without_a_link_goes_through_the_pcs() {
        let p = Arc::new(generic_printer());
        assert!(p.device_link.is_none());
        let direct = ColorOptions::new(p.clone());
        let mut o = direct.clone();
        o.chain = ColorChain::Reference {
            profile: reference(),
            variant: Intent::Perceptual,
        };
        assert_eq!(o.route(), Route::ViaPcs);
        assert!(
            o.route_note().contains("no device link"),
            "{}",
            o.route_note()
        );
        // Cached like the direct transform, and separate from it.
        let (a, b) = (
            separation_transform(&o).unwrap(),
            separation_transform(&o).unwrap(),
        );
        assert!(Arc::ptr_eq(&a, &b));
        assert!(!Arc::ptr_eq(&a, &separation_transform(&direct).unwrap()));
        // The reference's smaller gamut desaturates pure red: cyan creeps in
        // and magenta drops, unlike the direct chain.
        let (d, r) = (
            direct.ink_for([255, 0, 0]).unwrap(),
            o.ink_for([255, 0, 0]).unwrap(),
        );
        assert!(d != r, "{d:?} {r:?}");
        assert!(
            r[1] > d[1] + 0.05 && r[2] < d[2],
            "direct {d:?} reference {r:?}"
        );
        // White stays clean, black stays inked.
        assert!(
            o.ink_for([255, 255, 255])
                .unwrap()
                .iter()
                .all(|v| *v < 0.01)
        );
        assert!(o.ink_for([0, 0, 0]).unwrap().iter().sum::<f32>() > 1.0);
        // The proof works on the new chain too.
        let img = RgbaImage::from_pixel(2, 1, Rgba([255, 0, 0, 255]));
        assert_eq!(o.proof(&img).unwrap().dimensions(), (2, 1));
    }

    #[test]
    fn reference_chain_uses_the_packages_device_link() {
        // A link reference → reference passes the reference's CMYK through
        // unchanged, so the result shows the reference's heavy black (GCR
        // 0.9), not the printer profile's (0.5) as the PCS route would.
        let link = link_icc(&reference_cmyk_icc(), &reference_cmyk_icc());
        let p = Arc::new(package_with_link("Ref test CMYK", &link));
        let l = p.device_link.as_ref().expect("link loaded");
        assert_eq!(l.name, "link.icc");
        assert_eq!(l.normalization.as_deref(), Some("Ref test CMYK"));
        assert_eq!(l.tuning.as_deref(), Some("Perceptual"));
        let mut o = ColorOptions::new(p.clone());
        o.calibration = false;
        o.ink_limit = false;
        o.chain = ColorChain::Reference {
            profile: reference(),
            variant: Intent::Perceptual,
        };
        assert_eq!(o.route(), Route::Link);
        assert!(o.route_note().contains("device link"), "{}", o.route_note());
        let via_link = o.ink_for([90, 90, 90]).unwrap();

        // Same package without the link member: the PCS route.
        let mut no_link = (*p).clone();
        no_link.device_link = None;
        let mut q = o.clone();
        q.printer = Arc::new(no_link);
        assert_eq!(q.route(), Route::ViaPcs);
        let via_pcs = q.ink_for([90, 90, 90]).unwrap();
        assert!(
            via_link[0] > via_pcs[0] + 0.1,
            "K via link {via_link:?} vs PCS {via_pcs:?}"
        );
        // A link made for another CMYK space is not applied to this reference.
        let other = Arc::new(package_with_link("ISO Coated v2 (ECI)", &link));
        let mut m = o.clone();
        m.printer = other;
        assert_eq!(m.route(), Route::ViaPcs);
        assert!(
            m.route_note().contains("ISO Coated v2 (ECI)"),
            "{}",
            m.route_note()
        );
        // Calibration and the ink limit still apply after the link.
        o.calibration = true;
        o.ink_limit = true;
        let black = o.ink_for([0, 0, 0]).unwrap();
        assert!(black[0] <= 0.5 + 1e-6 && black.iter().sum::<f32>() <= 1.5 + 1e-4);
    }

    #[test]
    fn finds_the_installed_reference_the_link_names() {
        let link = link_icc(&reference_cmyk_icc(), &reference_cmyk_icc());
        let p = package_with_link("Ref test CMYK", &link);
        let l = p.device_link.as_ref().unwrap();
        let root = std::env::temp_dir().join(format!("opendtf-findref-{}", std::process::id()));
        let (a, b) = (root.join("user"), root.join("system/sub"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        // Wrong profiles first: a generic CMYK one and junk with an .icc name.
        std::fs::write(a.join("Generic.icc"), generic_cmyk_icc()).unwrap();
        std::fs::write(a.join("broken.icc"), b"not a profile").unwrap();
        let dirs = [a.clone(), root.join("missing"), root.join("system")];
        assert!(
            ReferenceProfile::find_for(l, &dirs).is_none(),
            "nothing matches yet"
        );
        // Found by description in a subfolder, whatever the file is called.
        std::fs::write(b.join("press.ICM"), reference_cmyk_icc()).unwrap();
        let r = ReferenceProfile::find_for(l, &dirs).expect("found by description");
        assert_eq!(r.path, b.join("press.ICM"));
        // A link without a recorded space never guesses.
        let mut bare = l.clone();
        bare.normalization = None;
        assert!(ReferenceProfile::find_for(&bare, &dirs).is_none());
        let _ = std::fs::remove_dir_all(&root);
        assert!(!system_profile_dirs().is_empty());
    }

    #[test]
    fn link_normalization_matches_names_loosely() {
        let link = DeviceLink {
            name: "l".into(),
            normalization: Some("ISO Coated v2 (ECI)".into()),
            tuning: None,
            icc: Arc::new(
                IccProfile::from_bytes(link_icc(&generic_cmyk_icc(), &generic_cmyk_icc()), "l")
                    .unwrap(),
            ),
        };
        let mut r = reference();
        assert!(!link.accepts(&r));
        r.path = PathBuf::from("/profiles/ISOcoated_v2_eci.icc");
        assert!(link.accepts(&r), "file name matches");
        let open = DeviceLink {
            normalization: None,
            ..link
        };
        assert!(open.accepts(&reference()));
    }

    /// The real reference chain, with your package (`OPENDTF_PMM`) and the
    /// ECI reference profile (`OPENDTF_REF_ICC`); neither is in the repo.
    #[test]
    fn vendor_reference_chain_gives_plausible_ink() {
        let (Some(pmm), Some(rf)) = (
            std::env::var_os("OPENDTF_PMM"),
            std::env::var_os("OPENDTF_REF_ICC"),
        ) else {
            eprintln!("skipped: set OPENDTF_PMM and OPENDTF_REF_ICC");
            return;
        };
        let (pmm, rf) = (Path::new(&pmm), Path::new(&rf));
        if !pmm.exists() || !rf.exists() {
            eprintln!("skipped: profile files not present");
            return;
        }
        let p = Arc::new(PrinterProfile::load(pmm).unwrap());
        let limit = p
            .calibration
            .as_ref()
            .and_then(|c| c.total_ink_limit)
            .unwrap()
            / 100.0;
        let mut o = ColorOptions::new(p);
        o.chain = ColorChain::Reference {
            profile: ReferenceProfile::load(rf).unwrap(),
            variant: Intent::Perceptual,
        };
        assert_eq!(o.route(), Route::Link, "{}", o.route_note());
        let [k, c, m, y] = o.ink_for([255, 0, 0]).unwrap();
        assert!(
            m > 0.2 && y > 0.2 && c < 0.1 && k < 0.05,
            "red {k} {c} {m} {y}"
        );
        assert!(
            o.ink_for([255, 255, 255])
                .unwrap()
                .iter()
                .all(|v| *v < 0.01)
        );
        for v in (0..=255).step_by(51) {
            let sum: f32 = o.ink_for([v as u8, 0, 255 - v as u8]).unwrap().iter().sum();
            assert!(sum <= limit + 1e-4);
        }
    }

    // ── input formats ─────────────────────────────────────────────────

    fn sample_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("opendtf-formats-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn two_color() -> RgbaImage {
        RgbaImage::from_fn(32, 16, |x, _| {
            if x < 16 {
                Rgba([220, 30, 40, 255])
            } else {
                Rgba([30, 90, 200, 255])
            }
        })
    }

    #[test]
    fn opens_webp_and_gif() {
        let d = sample_dir("raster");
        let img = two_color();
        for ext in ["webp", "gif"] {
            let p = d.join(format!("s.{ext}"));
            img.save(&p).unwrap();
            assert!(is_supported_image(&p));
            let (got, _) = open_image(&p).unwrap();
            let got = got.to_rgba8();
            assert_eq!(got.dimensions(), (32, 16), "{ext}");
            let (a, b) = (got.get_pixel(4, 8).0, got.get_pixel(28, 8).0);
            assert!(a[0] > 180 && a[2] < 90, "{ext} left {a:?}");
            assert!(b[2] > 160 && b[0] < 80, "{ext} right {b:?}");
        }
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn opens_svg_and_pdf_through_the_same_path() {
        let d = sample_dir("vector");
        let svg = d.join("badge.svg");
        std::fs::write(&svg, crate::vector::tests::SVG).unwrap();
        let (img, icc) = open_image(&svg).unwrap();
        assert!(icc.is_none());
        // 2 × 1 in at 600 dpi.
        assert_eq!((img.width(), img.height()), (1200, 600));
        #[cfg(feature = "pdf")]
        {
            let pdf = d.join("page.pdf");
            std::fs::write(&pdf, crate::vector::tests::tiny_pdf()).unwrap();
            let (img, _) = open_image(&pdf).unwrap();
            assert_eq!((img.width(), img.height()), (1200, 600));
        }
        std::fs::remove_dir_all(d).ok();
    }

    /// `test-images/tiny-red-blue.heic` was made with macOS `sips` from a
    /// 32 × 16 PNG, red left half, blue right half (no pure-Rust encoder).
    #[cfg(feature = "heic")]
    #[test]
    fn opens_heic() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-images/tiny-red-blue.heic");
        assert!(is_supported_image(&p));
        let (img, _icc) = open_image(&p).unwrap();
        let img = img.to_rgba8();
        assert_eq!(img.dimensions(), (32, 16));
        let (a, b) = (img.get_pixel(4, 8).0, img.get_pixel(28, 8).0);
        assert!(a[0] > 180 && a[2] < 90, "left {a:?}");
        assert!(b[2] > 160 && b[0] < 80, "right {b:?}");
    }
}
