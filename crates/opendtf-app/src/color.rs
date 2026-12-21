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
    /// Look for the printer's profile package at launch when none is loaded
    /// ([`Self::auto_printer`]). Off once the user picks the built-in
    /// conversion, so that choice sticks.
    pub auto_profile: bool,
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
            auto_profile: true,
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

    pub fn printer_name(&self) -> String {
        self.printer
            .as_ref()
            .map_or_else(|| "Built-in M1630 profile".into(), |p| p.name.clone())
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

    /// Load the printer's profile package if none is loaded yet and the user
    /// hasn't chosen the built-in conversion: the printer's software ships
    /// with one (`.pmm`), and owners usually still have it in Downloads, on
    /// the Desktop or in the vendor software's folders. Returns the path
    /// loaded.
    pub fn auto_printer(&mut self) -> Option<PathBuf> {
        if !self.wants_auto_printer() {
            return None;
        }
        self.auto_printer_from(printer_candidates())
    }

    /// No printer profile yet and automatic loading is on: start-up looks
    /// for a package (see [`ColorSettings::auto_printer`]).
    pub fn wants_auto_printer(&self) -> bool {
        self.printer.is_none() && self.auto_profile
    }

    /// [`ColorSettings::auto_printer`] with the search already done (on a
    /// worker: [`printer_candidates`]).
    pub fn auto_printer_from(&mut self, found: Vec<PathBuf>) -> Option<PathBuf> {
        if !self.wants_auto_printer() {
            return None;
        }
        let path = found.into_iter().find(|p| self.load_printer(p))?;
        self.error = None;
        Some(path)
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
        if !self.auto_profile {
            s += "auto_profile=0\n";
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
                "auto_profile" => self.auto_profile = flag,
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

/// Where printer profile packages usually are: the user's Downloads,
/// Desktop and Documents (two levels deep), OpenDTF's `profiles` folder, and
/// on Windows the vendor software's folders. Each entry is
/// `(folder, depth, only folders whose name looks like the vendor software)`.
fn profile_search_dirs() -> Vec<(PathBuf, usize, bool)> {
    let var = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let home = var(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let mut d = Vec::new();
    if let Some(s) =
        ColorSettings::settings_path().and_then(|p| p.parent().map(|d| d.join("profiles")))
    {
        d.push((s, 1, false));
    }
    if let Some(h) = &home {
        for sub in ["Downloads", "Desktop", "Documents"] {
            d.push((h.join(sub), 2, false));
        }
        d.push((h.clone(), 0, false));
    }
    if cfg!(windows) {
        for k in ["ProgramFiles", "ProgramFiles(x86)", "ProgramData", "PUBLIC"] {
            if let Some(p) = var(k) {
                d.push((p, 4, true));
            }
        }
    }
    d
}

/// Printer profile packages in the usual places, best first (slow: walks
/// folders; run it off the UI thread).
pub fn printer_candidates() -> Vec<PathBuf> {
    find_printer_packages(&profile_search_dirs())
}

/// Folder names that look like the printer's software.
fn vendorish(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["colorbox", "printfactory", "lancelot", "m1630", "dtf"]
        .iter()
        .any(|k| n.contains(k))
}

/// `.pmm` packages under `dirs`, best first: names that mention the M1630 /
/// F1080-DTF profile first, then the newest.
pub fn find_printer_packages(dirs: &[(PathBuf, usize, bool)]) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: usize, vendor_only: bool, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if p.is_dir() {
                if depth > 0 && !name.starts_with('.') && (!vendor_only || vendorish(&name)) {
                    // Inside the vendor's folder, look everywhere.
                    walk(&p, depth - 1, false, out);
                }
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("pmm")) {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    for (d, depth, vendor_only) in dirs {
        walk(d, *depth, *vendor_only, &mut out);
    }
    out.sort();
    out.dedup();
    let rank = |p: &PathBuf| {
        let n = p
            .file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let named = n.contains("m1630") || n.contains("f1080") || n.contains("dtf");
        let age = std::fs::metadata(p)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .unwrap_or(std::time::Duration::MAX);
        (!named, age)
    };
    out.sort_by_key(rank);
    out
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

    #[test]
    fn printer_packages_are_found_in_likely_places_best_first() {
        let root = std::env::temp_dir().join(format!("opendtf-findpmm-{}", std::process::id()));
        let (dl, pf) = (
            root.join("Downloads/Lancelot driver"),
            root.join("Program Files"),
        );
        for d in [&dl, &pf.join("Colorbox/Profiles"), &pf.join("Other app")] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(dl.join("old-profile.pmm"), b"x").unwrap();
        std::fs::write(
            pf.join("Colorbox/Profiles/Colorbox Printer-F1080-DTF.pmm"),
            b"x",
        )
        .unwrap();
        std::fs::write(pf.join("Other app/unrelated.pmm"), b"x").unwrap();
        std::fs::write(dl.join("notes.txt"), b"x").unwrap();
        let found =
            find_printer_packages(&[(root.join("Downloads"), 2, false), (pf.clone(), 4, true)]);
        let names: Vec<String> = found
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        // The named package first; the unrelated program's folder is skipped.
        assert_eq!(names, ["Colorbox Printer-F1080-DTF.pmm", "old-profile.pmm"]);
        // A user who chose the built-in conversion isn't overridden.
        let mut c = ColorSettings::new();
        c.auto_profile = false;
        assert!(c.auto_printer().is_none());
        let t = c.to_text();
        assert!(t.contains("auto_profile=0"));
        let mut d = ColorSettings::new();
        d.apply_text(&t);
        assert!(!d.auto_profile);
        std::fs::remove_dir_all(root).ok();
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
