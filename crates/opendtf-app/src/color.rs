//! Color management state for the app: the printer profile (a vendor `.pmm`
//! package or an `.icc`), the source profile choice, intent and switches.
//!
//! Only the profile *paths* and choices are saved (`color-settings.txt` next
//! to the start-up script in the app-support folder), never profile data.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

use image::RgbaImage;
use opendtf_rip::color::{
    ColorChain, ColorOptions, IccProfile, Intent, PrinterProfile, ReferenceProfile, SourceProfile,
};

/// Settings file name, in the start-up script's directory.
const FILE: &str = "color-settings.txt";
/// The earlier name: read when the new file isn't there yet.
const OLD_FILE: &str = "colour-settings.txt";

/// Variants offered for the reference chain (Colorbox's "Variant").
pub const VARIANTS: [Intent; 3] = [
    Intent::Perceptual,
    Intent::RelativeColorimetric,
    Intent::Saturation,
];

/// Source profile choices in the UI, in order.
pub const SOURCES: [&str; 5] = [
    "Embedded (else sRGB)",
    "sRGB",
    "Adobe RGB (1998)",
    "Display P3",
    "File…",
];

#[derive(Default)]
pub struct ColorSettings {
    /// `None` = built-in (uncalibrated) conversion.
    pub printer: Option<Arc<PrinterProfile>>,
    pub source: SourceProfile,
    /// Path of a [`SourceProfile::File`] profile, for saving.
    pub source_path: Option<PathBuf>,
    pub intent: Intent,
    pub bpc: bool,
    pub calibration: bool,
    pub ink_limit: bool,
    /// Convert like Colorbox: through `reference` and the package's device
    /// link. Off (or no reference loaded) = direct.
    pub use_reference: bool,
    /// The CMYK reference profile (e.g. ISOcoated_v2_eci.icc).
    pub reference: Option<ReferenceProfile>,
    /// Intent of the reference chain.
    pub variant: Intent,
    /// Profiles embedded in loaded artwork, keyed by the decoded image.
    embedded: Vec<(Weak<RgbaImage>, Arc<IccProfile>)>,
    /// Last load error, shown in the Color section.
    pub error: Option<String>,
}

impl ColorSettings {
    pub fn new() -> Self {
        Self {
            bpc: true,
            calibration: true,
            ink_limit: true,
            // The package's own route (reference + device link) is the
            // default; without a reference it falls back to the profile.
            use_reference: true,
            ..Default::default()
        }
    }

    /// Settings for a job of `img` (the item's unhalftoned source image is
    /// what carries the embedded profile). `None` = built-in conversion.
    pub fn options_for(&self, source: &Arc<RgbaImage>) -> Option<ColorOptions> {
        let printer = self.printer.clone()?;
        let mut o = ColorOptions::new(printer);
        o.source = self.source.clone();
        o.embedded = self.embedded_for(source);
        o.intent = self.intent;
        o.black_point_compensation = self.bpc;
        o.calibration = self.calibration;
        o.ink_limit = self.ink_limit;
        o.chain = match (&self.reference, self.use_reference) {
            (Some(r), true) => ColorChain::Reference {
                profile: r.clone(),
                variant: self.variant,
            },
            _ => ColorChain::Direct,
        };
        Some(o)
    }

    pub fn embedded_for(&self, img: &Arc<RgbaImage>) -> Option<Arc<IccProfile>> {
        self.embedded
            .iter()
            .find(|(w, _)| w.upgrade().is_some_and(|i| Arc::ptr_eq(&i, img)))
            .map(|(_, p)| p.clone())
    }

    /// Remember the profile embedded in a freshly loaded image.
    pub fn register_embedded(&mut self, img: &Arc<RgbaImage>, icc: Option<Vec<u8>>) {
        self.embedded.retain(|(w, _)| w.strong_count() > 0);
        if let Some(p) = icc.and_then(opendtf_rip::color::embedded_profile) {
            self.embedded.push((Arc::downgrade(img), p));
        }
    }

    /// The loaded profile's name, or the built-in one this printer uses.
    pub fn printer_name(&self, builtin: opendtf_protocol::printers::ColorBuiltin) -> String {
        self.printer
            .as_ref()
            .map_or_else(|| builtin.label().into(), |p| p.name.clone())
    }

    pub fn source_index(&self) -> usize {
        match self.source {
            SourceProfile::Embedded => 0,
            SourceProfile::Srgb => 1,
            SourceProfile::AdobeRgb => 2,
            SourceProfile::DisplayP3 => 3,
            SourceProfile::File(_) => 4,
        }
    }

    pub fn set_source_index(&mut self, i: usize) {
        self.source = match i {
            1 => SourceProfile::Srgb,
            2 => SourceProfile::AdobeRgb,
            3 => SourceProfile::DisplayP3,
            _ => SourceProfile::Embedded,
        };
        self.source_path = None;
    }

    pub fn load_printer(&mut self, path: &Path) -> bool {
        match PrinterProfile::load(path) {
            Ok(p) => {
                self.printer = Some(Arc::new(p));
                self.error = None;
                true
            }
            Err(e) => {
                self.error = Some(format!("Couldn't load {}: {e}", file_name(path)));
                false
            }
        }
    }

    /// The CMYK space the loaded package's device link expects (e.g.
    /// "ISO Coated v2 (ECI)"), when it names one.
    pub fn wanted_reference(&self) -> Option<String> {
        self.printer
            .as_ref()?
            .device_link
            .as_ref()?
            .normalization
            .clone()
    }

    /// Set up the reference chain the way the package was built for, as
    /// Colorbox does: when the printer profile carries a device link and the
    /// matching reference is installed (searched in `dirs`), load it, switch
    /// the conversion to "via reference" and pick the link's own variant.
    /// Returns whether the chain is now set up. A reference the user already
    /// chose that fits the link is kept.
    pub fn auto_reference(&mut self, dirs: &[PathBuf]) -> bool {
        let Some(link) = self.printer.as_ref().and_then(|p| p.device_link.clone()) else {
            return false;
        };
        let fits = self.reference.as_ref().is_some_and(|r| link.accepts(r));
        if !fits {
            match ReferenceProfile::find_for(&link, dirs) {
                Some(r) => self.reference = Some(r),
                None => return false,
            }
        }
        self.use_reference = true;
        if let Some(v) = link.tuning.as_deref().and_then(|t| {
            VARIANTS
                .into_iter()
                .find(|i| i.name().eq_ignore_ascii_case(t.trim()))
        }) {
            self.variant = v;
        }
        true
    }

    /// Where [`Self::auto_reference`] looks: OpenDTF's own `profiles` folder
    /// (next to the settings), the printer package's folder, then the
    /// system's ICC folders.
    pub fn reference_dirs(&self) -> Vec<PathBuf> {
        let mut d = Vec::new();
        if let Some(s) = Self::settings_path().and_then(|p| p.parent().map(|d| d.join("profiles")))
        {
            d.push(s);
        }
        if let Some(p) = self
            .printer
            .as_ref()
            .and_then(|p| p.path.parent().map(Path::to_path_buf))
        {
            d.push(p);
        }
        d.extend(opendtf_rip::color::system_profile_dirs());
        d
    }

    pub fn load_reference(&mut self, path: &Path) -> bool {
        match ReferenceProfile::load(path) {
            Ok(r) => {
                self.reference = Some(r);
                self.error = None;
                true
            }
            Err(e) => {
                self.error = Some(format!(
                    "Couldn't use {} as the reference: {e}",
                    file_name(path)
                ));
                false
            }
        }
    }

    /// How the reference chain will run with the loaded printer profile
    /// (`None` when it is off or incomplete).
    pub fn route_note(&self) -> Option<String> {
        let printer = self.printer.clone()?;
        let reference = self.reference.clone().filter(|_| self.use_reference)?;
        let mut o = ColorOptions::new(printer);
        o.chain = ColorChain::Reference {
            profile: reference,
            variant: self.variant,
        };
        Some(o.route_note())
    }

    pub fn variant_index(&self) -> usize {
        VARIANTS
            .iter()
            .position(|v| *v == self.variant)
            .unwrap_or(0)
    }

    pub fn load_source(&mut self, path: &Path) -> bool {
        match IccProfile::load(path) {
            Ok(p) if p.is_rgb() => {
                self.source = SourceProfile::File(Arc::new(p));
                self.source_path = Some(path.to_path_buf());
                self.error = None;
                true
            }
            Ok(p) => {
                self.error = Some(format!("“{}” is not an RGB profile", p.name));
                false
            }
            Err(e) => {
                self.error = Some(format!("Couldn't load {}: {e}", file_name(path)));
                false
            }
        }
    }

    // ── persistence ───────────────────────────────────────────────────

    pub fn settings_path() -> Option<PathBuf> {
        opendtf_protocol::startup::default_script_path()
            .and_then(|p| p.parent().map(|d| d.join(FILE)))
    }

    pub fn to_text(&self) -> String {
        let intent = Intent::ALL
            .iter()
            .position(|i| *i == self.intent)
            .unwrap_or(0);
        let mut s = String::new();
        if let Some(p) = &self.printer {
            s += &format!("printer={}\n", p.path.display());
        }
        s += &format!("source={}\n", self.source_index());
        if let Some(p) = &self.source_path {
            s += &format!("source_file={}\n", p.display());
        }
        s += &format!(
            "intent={intent}\nbpc={}\ncalibration={}\nink_limit={}\n",
            self.bpc as u8, self.calibration as u8, self.ink_limit as u8
        );
        s += &format!(
            "chain={}\nvariant={}\n",
            if self.use_reference {
                "reference"
            } else {
                "direct"
            },
            self.variant_index()
        );
        if let Some(r) = &self.reference {
            s += &format!("reference_file={}\n", r.path.display());
        }
        s
    }

    /// Apply saved settings. Profiles that no longer load are skipped (with
    /// the error shown in the Color section).
    pub fn apply_text(&mut self, text: &str) {
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let flag = v.trim() == "1";
            match k.trim() {
                "printer" if !v.is_empty() => {
                    self.load_printer(Path::new(v));
                }
                "source" => self.set_source_index(v.trim().parse().unwrap_or(0)),
                "source_file" if !v.is_empty() => {
                    self.load_source(Path::new(v));
                }
                "intent" => {
                    self.intent = Intent::ALL
                        .get(v.trim().parse::<usize>().unwrap_or(0))
                        .copied()
                        .unwrap_or_default()
                }
                "bpc" => self.bpc = flag,
                "calibration" => self.calibration = flag,
                "ink_limit" => self.ink_limit = flag,
                "chain" => self.use_reference = v.trim() == "reference",
                // Older files: OpenDTF no longer looks for packages itself.
                "auto_profile" => {}
                "variant" => {
                    self.variant = VARIANTS
                        .get(v.trim().parse::<usize>().unwrap_or(0))
                        .copied()
                        .unwrap_or_default()
                }
                "reference_file" if !v.is_empty() => {
                    self.load_reference(Path::new(v));
                }
                _ => {}
            }
        }
    }

    pub fn load_saved(&mut self) {
        let Some(path) = Self::settings_path() else {
            return;
        };
        let old = path.with_file_name(OLD_FILE);
        if let Ok(t) = std::fs::read_to_string(&path).or_else(|_| std::fs::read_to_string(old)) {
            self.apply_text(&t);
        }
    }

    pub fn save(&self) {
        let Some(path) = Self::settings_path() else {
            return;
        };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, self.to_text());
    }
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_without_profile_data() {
        let mut c = ColorSettings::new();
        c.intent = Intent::RelativeColorimetric;
        c.bpc = false;
        c.set_source_index(2);
        let t = c.to_text();
        assert!(!t.contains("printer="), "no printer: nothing saved");
        let mut d = ColorSettings::new();
        d.apply_text(&t);
        assert_eq!(d.intent, Intent::RelativeColorimetric);
        assert!(!d.bpc && d.calibration && d.ink_limit);
        assert_eq!(d.source, SourceProfile::AdobeRgb);
        assert!(d.use_reference && d.variant == Intent::Perceptual);
        // Older files (no chain keys) get the default reference route.
        let mut e = ColorSettings::new();
        e.apply_text("intent=1\nbpc=1\ncalibration=1\nink_limit=1\n");
        assert!(e.use_reference && e.reference.is_none());
        // A missing printer profile is reported, not fatal.
        d.apply_text("printer=/nonexistent/profile.pmm\n");
        assert!(d.printer.is_none() && d.error.is_some());
    }

    #[test]
    fn reference_settings_round_trip() {
        let dir = std::env::temp_dir().join(format!("opendtf-ref-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let rf = dir.join("ref.icc");
        std::fs::write(&rf, opendtf_rip::color::synthetic::reference_cmyk_icc()).unwrap();
        let mut c = ColorSettings::new();
        assert!(c.load_reference(&rf));
        c.use_reference = true;
        c.variant = Intent::Saturation;
        let t = c.to_text();
        assert!(t.contains("chain=reference") && t.contains("reference_file="));
        let mut d = ColorSettings::new();
        d.apply_text(&t);
        assert!(d.use_reference);
        assert_eq!(d.variant, Intent::Saturation);
        assert_eq!(
            d.reference.as_ref().map(|r| r.path.clone()),
            Some(rf.clone())
        );
        // With a printer profile, the options carry the reference chain.
        d.printer = Some(Arc::new(opendtf_rip::color::synthetic::generic_printer()));
        let img = Arc::new(RgbaImage::new(1, 1));
        assert!(matches!(
            d.options_for(&img).unwrap().chain,
            ColorChain::Reference {
                variant: Intent::Saturation,
                ..
            }
        ));
        d.use_reference = false;
        assert_eq!(d.options_for(&img).unwrap().chain, ColorChain::Direct);
        // An RGB profile is refused as the reference, with a message.
        let srgb = dir.join("srgb.icc");
        std::fs::write(&srgb, opendtf_rip::color::Builtin::Srgb.profile().bytes()).unwrap();
        assert!(!d.load_reference(&srgb));
        assert!(
            d.error
                .as_deref()
                .unwrap()
                .contains("not a CMYK output profile")
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn auto_reference_sets_up_the_chain_the_package_names() {
        use opendtf_rip::color::DeviceLink;
        let dir = std::env::temp_dir().join(format!("opendtf-autoref-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ref_icc = opendtf_rip::color::synthetic::reference_cmyk_icc();
        let mut printer = opendtf_rip::color::synthetic::generic_printer();
        printer.device_link = Some(DeviceLink {
            name: "link.icc".into(),
            normalization: Some("Ref test CMYK".into()),
            tuning: Some("Saturation".into()),
            icc: Arc::new(IccProfile::from_bytes(ref_icc.clone(), "link").unwrap()),
        });
        let mut c = ColorSettings::new();
        c.use_reference = false;
        // No printer profile, or nothing installed: nothing changes.
        assert!(!c.auto_reference(std::slice::from_ref(&dir)));
        c.printer = Some(Arc::new(printer));
        assert_eq!(c.wanted_reference().as_deref(), Some("Ref test CMYK"));
        assert!(!c.auto_reference(std::slice::from_ref(&dir)));
        assert!(!c.use_reference && c.reference.is_none());
        // Installed: found, switched on, with the link's own variant.
        std::fs::write(dir.join("Ref_test_CMYK.icc"), &ref_icc).unwrap();
        assert!(c.auto_reference(std::slice::from_ref(&dir)));
        assert!(c.use_reference && c.reference.is_some());
        assert_eq!(c.variant, Intent::Saturation);
        // A fitting reference already chosen is kept (no search needed).
        std::fs::remove_dir_all(&dir).ok();
        c.use_reference = false;
        assert!(c.auto_reference(&[]));
        assert!(c.use_reference);
    }

    /// Nothing is looked for or loaded on its own: a saved file (loaded on
    /// purpose) still loads; an old `auto_profile` line changes nothing.
    #[test]
    fn only_a_chosen_printer_profile_loads() {
        let c = ColorSettings::new();
        assert!(c.printer.is_none(), "a new install uses the built-in");
        let dir = std::env::temp_dir().join(format!("opendtf-chosen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let icc = dir.join("printer.icc");
        std::fs::write(&icc, opendtf_rip::color::synthetic::reference_cmyk_icc()).unwrap();
        let mut d = ColorSettings::new();
        d.apply_text("auto_profile=1\n");
        assert!(d.printer.is_none());
        assert!(d.load_printer(&icc), "{:?}", d.error);
        let mut e = ColorSettings::new();
        e.apply_text(&d.to_text());
        assert_eq!(e.printer.as_ref().map(|p| p.path.clone()), Some(icc));
        assert!(!d.to_text().contains("auto_profile"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn embedded_profiles_follow_the_image() {
        let mut c = ColorSettings::new();
        let a = Arc::new(RgbaImage::new(1, 1));
        let b = Arc::new(RgbaImage::new(1, 1));
        let srgb = opendtf_rip::color::Builtin::AdobeRgb.profile();
        c.register_embedded(&a, Some(srgb.bytes().to_vec()));
        c.register_embedded(&b, None);
        assert!(c.embedded_for(&a).is_some());
        assert!(c.embedded_for(&b).is_none());
        // Built-in: no options at all.
        assert!(c.options_for(&a).is_none());
    }
}
