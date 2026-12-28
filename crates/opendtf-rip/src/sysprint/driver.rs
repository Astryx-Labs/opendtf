//! A computer printer driver's own settings (paper type, quality, color
//! adjustment and the rest), read so Settings can show them by the
//! driver's names, and sent with each job.
//!
//! **CUPS (macOS, Linux).** `lpoptions -p QUEUE -l` lists each option as
//! `KEY/Label: choice *default choice …`. The choices' names come from the
//! queue's PPD (`/private/etc/cups/ppd/QUEUE.ppd` on macOS,
//! `/etc/cups/ppd/QUEUE.ppd` on Linux): `*OpenUI *KEY/Label: PickOne`, then
//! `*KEY choice/Name: …` lines up to `*CloseUI: *KEY` (PPD 4.3, with `<hex>`
//! escapes in names). Driverless queues (AirPrint, IPP Everywhere) have no
//! vendor PPD or a generated one; then the IPP keywords are named by a small
//! table ([`ipp_name`]). Chosen values go to `lp -o KEY=VALUE`; the queue's
//! own defaults (`lpoptions`) are never changed.
//!
//! **Windows.** Paper type and quality are the `DEVMODEW` fields
//! `dmMediaType` and `dmPrintQuality`/`dmYResolution`, with the names from
//! `DeviceCapabilitiesW` ([`opendtf_win::driver`]); everything else is in
//! the driver's own window, whose `DEVMODEW` is kept and used for each job.
//!
//! **Which options show.** Three come first when the driver has them
//! ([`Role`]), found by key or by words in the option's name ([`ROLES`]).
//! Options OpenDTF sets itself are hidden ([`hidden`]): the paper size,
//! borderless and page setup (OpenDTF picks the paper and margins), and
//! mirror (OpenDTF mirrors; a driver mirror would flip the print back).
//! Options with one choice are hidden too. An option with the same role and
//! the same choices as a shown one (Epson's `MediaType` beside
//! `EPIJ_Medi`) is its twin: hidden, and set to the same value.

use std::collections::BTreeMap;
use std::process::Command;

/// The three settings shown first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    PaperType,
    Quality,
    ColorAdjust,
}

impl Role {
    pub const ALL: [Role; 3] = [Role::PaperType, Role::Quality, Role::ColorAdjust];

    pub fn label(self) -> &'static str {
        match self {
            Role::PaperType => "Paper type",
            Role::Quality => "Quality",
            Role::ColorAdjust => "Color adjustment",
        }
    }
}

/// How each role is found: exact keys first, then words in the option's
/// name (lowercase), in this order.
pub const ROLES: [(Role, &[&str], &[&str]); 3] = [
    (
        Role::PaperType,
        &["MediaType", "media-type", "dmMediaType"],
        &["media type", "paper type", "type of paper"],
    ),
    (
        Role::Quality,
        &["cupsPrintQuality", "print-quality", "dmPrintQuality"],
        &["print quality", "quality"],
    ),
    (
        Role::ColorAdjust,
        &["ColorAdjustment", "ColorMatching"],
        &[
            "color adjustment",
            "colour adjustment",
            "color settings",
            "color correction",
            "color matching",
            "colormatching",
            "color management",
        ],
    ),
];

/// Keys OpenDTF sets itself, never shown or sent from here.
const HIDDEN_KEYS: &[&str] = &[
    "PageSize",
    "PageRegion",
    "media",
    "media-col",
    "ImageableArea",
    "PaperDimension",
    "print-scaling",
    "fit-to-page",
    "scaling",
    "mirror",
    "MirrorPrint",
    "orientation-requested",
    "landscape",
    "copies",
];

/// Words in an option's name that mark it as OpenDTF's: paper size,
/// borderless and its expansion, page setup, mirror.
const HIDDEN_WORDS: &[&str] = &[
    "mirror",
    "flip",
    "borderless",
    "paper size",
    "page size",
    "media size",
    "page setup",
    "white borders",
    "expansion",
];

/// Whether OpenDTF hides an option (it sets these itself).
pub fn hidden(key: &str, label: &str) -> bool {
    let l = label.to_ascii_lowercase();
    HIDDEN_KEYS.iter().any(|k| k.eq_ignore_ascii_case(key))
        || HIDDEN_WORDS.iter().any(|w| l.contains(w))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// What's sent (`KEY=value`; on Windows the DEVMODE value).
    pub value: String,
    /// The driver's name for it.
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverOption {
    pub key: String,
    /// The driver's name for it.
    pub label: String,
    pub choices: Vec<Choice>,
    /// The printer's own default (CUPS `*`, Windows' current DEVMODE).
    pub default: Option<String>,
    pub role: Option<Role>,
    /// Hidden options kept in step with this one (set to the same value).
    pub twins: Vec<String>,
}

impl DriverOption {
    pub fn choice(&self, value: &str) -> Option<&Choice> {
        self.choices.iter().find(|c| c.value == value)
    }

    /// The value a job uses: the saved one, or the printer's default.
    pub fn value<'a>(&'a self, saved: &'a BTreeMap<String, String>) -> Option<&'a str> {
        saved
            .get(&self.key)
            .filter(|v| self.choice(v).is_some())
            .map(String::as_str)
            .or(self.default.as_deref())
    }
}

/// A choice that turns the driver's color adjustment off ("Off (No Color
/// Adjustment)", "None", "No color adjustment", "Disabled").
pub fn off_choice(label: &str) -> bool {
    let l = label.to_ascii_lowercase();
    l.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| w == "off" || w == "none" || w == "disabled")
        || l.contains("no color")
        || l.contains("no colour")
        || l.contains("no adjustment")
}

/// What a printer's driver offers.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DriverOptions {
    /// What the driver is, for the group's label ("Epson driver",
    /// "AirPrint", "Windows driver").
    pub label: String,
    /// AirPrint / IPP Everywhere: only the role settings show.
    pub driverless: bool,
    /// Windows: the driver's own window holds the rest.
    pub windows: bool,
    /// Shown options, roles first in [`Role::ALL`] order, then the driver's.
    pub options: Vec<DriverOption>,
}

impl DriverOptions {
    pub fn get(&self, key: &str) -> Option<&DriverOption> {
        self.options.iter().find(|o| o.key == key)
    }

    pub fn role(&self, r: Role) -> Option<&DriverOption> {
        self.options.iter().find(|o| o.role == Some(r))
    }

    /// Everything else ("Show all…").
    pub fn others(&self) -> impl Iterator<Item = &DriverOption> {
        self.options.iter().filter(|o| o.role.is_none())
    }

    /// The driver adjusts color on top of OpenDTF's profile: `Some(true)`
    /// when its color adjustment is set to a choice that isn't off and an
    /// off choice exists; `Some(false)` when it's off; `None` when unknown.
    pub fn color_adjust_on(&self, saved: &BTreeMap<String, String>) -> Option<bool> {
        let o = self.role(Role::ColorAdjust)?;
        o.choices
            .iter()
            .any(|c| off_choice(&c.label))
            .then_some(())?;
        let v = o.value(saved)?;
        Some(!off_choice(&o.choice(v)?.label))
    }

    /// What to save when `key` is set to `value`: the option and its twins
    /// set, or removed when it's the printer's default (only changes are
    /// kept).
    pub fn set(&self, saved: &mut BTreeMap<String, String>, key: &str, value: &str) {
        let Some(o) = self.get(key) else {
            return;
        };
        if o.choice(value).is_none() {
            return;
        }
        let keys = std::iter::once(&o.key).chain(o.twins.iter());
        if o.default.as_deref() == Some(value) {
            for k in keys {
                saved.remove(k);
            }
        } else {
            for k in keys {
                saved.insert(k.clone(), value.to_string());
            }
        }
    }
}

// ── CUPS ──────────────────────────────────────────────────────────────

/// One line of `lpoptions -l`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawOption {
    pub key: String,
    pub label: String,
    pub choices: Vec<String>,
    pub default: Option<String>,
}

/// `lpoptions -p QUEUE -l` output: `KEY/Label: a *b c`. `Custom.*`
/// choices (sizes typed in) are left out.
pub fn parse_lpoptions_l(out: &str) -> Vec<RawOption> {
    let mut v = Vec::new();
    for line in out.lines() {
        let Some((head, rest)) = line.split_once(": ") else {
            continue;
        };
        let (key, label) = match head.split_once('/') {
            Some((k, l)) => (k.trim(), l.trim()),
            None => (head.trim(), head.trim()),
        };
        if key.is_empty() || key.contains(char::is_whitespace) {
            continue;
        }
        let mut choices = Vec::new();
        let mut default = None;
        for t in rest.split_whitespace() {
            let (c, d) = match t.strip_prefix('*') {
                Some(c) => (c, true),
                None => (t, false),
            };
            if c.is_empty() || c.starts_with("Custom.") {
                continue;
            }
            if d {
                default = Some(c.to_string());
            }
            choices.push(c.to_string());
        }
        v.push(RawOption {
            key: key.to_string(),
            label: label.to_string(),
            choices,
            default,
        });
    }
    v
}

/// What a PPD says about the driver and its names.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ppd {
    pub manufacturer: String,
    pub nickname: String,
    /// Generated for a driverless queue (AirPrint, IPP Everywhere).
    pub driverless: bool,
    /// Option key → (its name, [(choice, its name)]).
    pub options: BTreeMap<String, (String, Vec<(String, String)>)>,
}

/// A PPD string with its `<hex>` escapes decoded (`<2F>` is `/`).
pub fn ppd_unescape(s: &str) -> String {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'<'
            && let Some(end) = s[i + 1..].find('>')
        {
            let hex: String = s[i + 1..i + 1 + end]
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            if !hex.is_empty()
                && hex.len().is_multiple_of(2)
                && hex.chars().all(|c| c.is_ascii_hexdigit())
            {
                for k in (0..hex.len()).step_by(2) {
                    out.push(u8::from_str_radix(&hex[k..k + 2], 16).unwrap_or(b'?'));
                }
                i += end + 2;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|e| e.into_bytes().iter().map(|&c| c as char).collect())
}

/// A PPD's text from its bytes (UTF-8, or ISO Latin-1 as most say).
pub fn ppd_text(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes.iter().map(|&c| c as char).collect(),
    }
}

fn quoted(v: &str) -> String {
    v.trim().trim_matches('"').trim().to_string()
}

/// The parts of a PPD used here: `*Manufacturer`, `*NickName`, whether it
/// was generated for a driverless queue, and each `*OpenUI` option's names.
pub fn parse_ppd(text: &str) -> Ppd {
    let mut p = Ppd::default();
    let mut open: Option<String> = None;
    for line in text.lines() {
        let line = line.trim_end();
        if let Some(v) = line.strip_prefix("*Manufacturer:") {
            p.manufacturer = quoted(v);
        } else if let Some(v) = line.strip_prefix("*NickName:") {
            p.nickname = quoted(v);
        } else if let Some(v) = line.strip_prefix("*APAirPrint:") {
            p.driverless |= quoted(v).eq_ignore_ascii_case("true");
        } else if line.starts_with("*cupsIPPEverywhere") || line.starts_with("*cupsPrintKit") {
            p.driverless = true;
        } else if let Some(rest) = line
            .strip_prefix("*OpenUI *")
            .or_else(|| line.strip_prefix("*JCLOpenUI *"))
        {
            let head = rest.split_once(':').map_or(rest, |(h, _)| h);
            let (key, label) = match head.split_once('/') {
                Some((k, l)) => (k.trim(), ppd_unescape(l.trim())),
                None => (head.trim(), head.trim().to_string()),
            };
            p.options.insert(key.to_string(), (label, Vec::new()));
            open = Some(key.to_string());
        } else if line.starts_with("*CloseUI") || line.starts_with("*JCLCloseUI") {
            open = None;
        } else if let Some(key) = &open
            && let Some(rest) = line.strip_prefix('*')
            && let Some(rest) = rest.strip_prefix(key.as_str())
            && let Some(rest) = rest.strip_prefix(' ')
        {
            // `*KEY choice/Name: "…"` (a name with ':' ends at the last
            // one before the value's quote).
            let head = match rest.find(": ") {
                Some(i) => &rest[..i],
                None => rest.split_once(':').map_or(rest, |(h, _)| h),
            };
            let (choice, name) = match head.split_once('/') {
                Some((c, n)) => (c.trim(), ppd_unescape(n.trim())),
                None => (head.trim(), head.trim().to_string()),
            };
            if !choice.is_empty()
                && let Some(o) = p.options.get_mut(key)
            {
                o.1.push((choice.to_string(), name));
            }
        }
    }
    let n = p.nickname.to_ascii_lowercase();
    if n.contains("airprint") || n.contains("ipp everywhere") || n.contains("driverless") {
        p.driverless = true;
    }
    p
}

/// Names for the IPP keywords driverless queues use, and a tidy fallback.
pub fn ipp_name(key: &str, value: &str) -> String {
    let known = match value {
        "stationery" => Some("Plain paper"),
        "photographic" => Some("Photo paper"),
        "photographic-glossy" => Some("Glossy photo paper"),
        "photographic-high-gloss" => Some("High-gloss photo paper"),
        "photographic-matte" => Some("Matte photo paper"),
        "photographic-semi-gloss" => Some("Semi-gloss photo paper"),
        "auto" => Some("Automatic"),
        "RGB" if key == "ColorModel" => Some("Color"),
        "Gray" | "Mono" if key == "ColorModel" => Some("Grayscale"),
        _ => None,
    };
    if let Some(k) = known {
        return k.to_string();
    }
    tidy(value)
}

/// Names for a few standard keys whose label is the key itself.
pub fn key_name(key: &str) -> String {
    match key {
        "MediaType" | "media-type" => "Media type".into(),
        "ColorModel" => "Color mode".into(),
        "cupsPrintQuality" | "print-quality" => "Print quality".into(),
        "InputSlot" => "Paper source".into(),
        "Duplex" => "Two-sided".into(),
        "Resolution" => "Resolution".into(),
        _ => tidy(key),
    }
}

/// `photographic-glossy` → `Photographic glossy`.
fn tidy(v: &str) -> String {
    let s = v.replace(['-', '_'], " ");
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// "EPSON" → "Epson"; short all-caps names like "HP" stay.
fn maker_name(m: &str) -> String {
    let m = m.trim();
    if m.len() <= 3 || m.chars().any(|c| c.is_ascii_lowercase()) {
        return m.to_string();
    }
    let mut c = m.chars();
    c.next()
        .map(|f| {
            f.to_uppercase()
                .chain(c.flat_map(char::to_lowercase))
                .collect()
        })
        .unwrap_or_default()
}

/// The driverless label on this system.
fn driverless_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "AirPrint"
    } else {
        "Driverless"
    }
}

/// The driver's settings from `lpoptions -l` and its PPD, if one was read.
pub fn build_cups(raw: &[RawOption], ppd: Option<&Ppd>) -> DriverOptions {
    let driverless = ppd.is_none_or(|p| p.driverless);
    let label = match ppd {
        Some(p) if !p.driverless && !p.manufacturer.is_empty() => {
            format!("{} driver", maker_name(&p.manufacturer))
        }
        Some(p) if !p.driverless => "Printer driver".into(),
        _ => driverless_label().into(),
    };
    let mut options: Vec<DriverOption> = Vec::new();
    for r in raw {
        let named = ppd.and_then(|p| p.options.get(&r.key));
        let mut label = named
            .map(|(l, _)| l.clone())
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| r.label.clone());
        if label.is_empty() || label == r.key {
            label = key_name(&r.key);
        }
        if hidden(&r.key, &label) {
            continue;
        }
        let choices: Vec<Choice> = r
            .choices
            .iter()
            .map(|c| Choice {
                value: c.clone(),
                label: named
                    .and_then(|(_, cs)| cs.iter().find(|(v, _)| v == c))
                    .map(|(_, n)| n.clone())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| ipp_name(&r.key, c)),
            })
            .collect();
        if choices.len() < 2 {
            continue;
        }
        options.push(DriverOption {
            key: r.key.clone(),
            label,
            choices,
            default: r.default.clone(),
            role: None,
            twins: Vec::new(),
        });
    }
    let mut d = DriverOptions {
        label,
        driverless,
        windows: false,
        options,
    };
    assign_roles(&mut d);
    if d.driverless {
        d.options.retain(|o| o.role.is_some());
    }
    d
}

/// Finds each role's option (names first, then keys, then Resolution for
/// quality), hides its twins, and puts the roles first.
fn assign_roles(d: &mut DriverOptions) {
    for (role, keys, words) in ROLES {
        let free = |o: &DriverOption| o.role.is_none();
        let by_name = d.options.iter().position(|o| {
            let l = o.label.to_ascii_lowercase();
            free(o) && words.iter().any(|w| l.contains(w))
        });
        let by_key = || {
            d.options
                .iter()
                .position(|o| free(o) && keys.iter().any(|k| k.eq_ignore_ascii_case(&o.key)))
        };
        let by_res = || {
            (role == Role::Quality)
                .then(|| {
                    d.options
                        .iter()
                        .position(|o| free(o) && o.key.eq_ignore_ascii_case("Resolution"))
                })
                .flatten()
        };
        let Some(i) = by_name.or_else(by_key).or_else(by_res) else {
            continue;
        };
        d.options[i].role = Some(role);
        let values: Vec<String> = d.options[i]
            .choices
            .iter()
            .map(|c| c.value.clone())
            .collect();
        // Twins: the same choices, and named or keyed for the same role.
        let twins: Vec<String> = d
            .options
            .iter()
            .enumerate()
            .filter(|(j, o)| {
                let l = o.label.to_ascii_lowercase();
                *j != i
                    && o.role.is_none()
                    && o.choices.len() == values.len()
                    && o.choices.iter().zip(&values).all(|(c, v)| &c.value == v)
                    && (words.iter().any(|w| l.contains(w))
                        || keys.iter().any(|k| k.eq_ignore_ascii_case(&o.key)))
            })
            .map(|(_, o)| o.key.clone())
            .collect();
        d.options.retain(|o| !twins.contains(&o.key));
        if let Some(o) = d.options.iter_mut().find(|o| o.role == Some(role)) {
            o.twins = twins;
        }
    }
    // Roles first, in order; the rest as the driver lists them.
    let mut first: Vec<DriverOption> = Vec::new();
    for r in Role::ALL {
        if let Some(i) = d.options.iter().position(|o| o.role == Some(r)) {
            first.push(d.options.remove(i));
        }
    }
    first.append(&mut d.options);
    d.options = first;
}

/// Where a queue's PPD is, if its name is a plain queue name.
pub fn ppd_path(queue: &str) -> Option<std::path::PathBuf> {
    if queue.is_empty()
        || queue.contains(['/', '\\'])
        || queue.contains("..")
        || queue.chars().any(char::is_control)
    {
        return None;
    }
    let dir = if cfg!(target_os = "macos") {
        "/private/etc/cups/ppd"
    } else {
        "/etc/cups/ppd"
    };
    Some(std::path::Path::new(dir).join(format!("{queue}.ppd")))
}

/// Read a CUPS queue's settings (`lpoptions -l`, and its PPD for names).
/// Changes nothing.
pub fn read_cups(queue: &str) -> Result<DriverOptions, String> {
    let mut c = Command::new("lpoptions");
    c.args(["-p", queue, "-l"]).env("LC_ALL", "C");
    let out = c.output().map_err(|e| format!("lpoptions: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("lpoptions: {}", err.trim()));
    }
    let raw = parse_lpoptions_l(&String::from_utf8_lossy(&out.stdout));
    let ppd = ppd_path(queue)
        .and_then(|p| std::fs::read(p).ok())
        .map(|b| parse_ppd(&ppd_text(&b)));
    Ok(build_cups(&raw, ppd.as_ref()))
}

/// What `lp` gets: `KEY=VALUE` for each saved setting whose key and value
/// are plain words and that OpenDTF doesn't set itself.
pub fn lp_options(saved: &BTreeMap<String, String>) -> Vec<String> {
    let word = |s: &str, extra: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c) || extra.contains(c))
    };
    saved
        .iter()
        .filter(|(k, v)| {
            word(k, "")
                && !k.starts_with('-')
                && word(v, "+,:@")
                && !hidden(k, "")
                && !k.starts_with("dm")
        })
        .map(|(k, v)| format!("{k}={v}"))
        .collect()
}

// ── Windows ───────────────────────────────────────────────────────────

/// The Windows keys in the saved settings.
pub const WIN_MEDIA: &str = "dmMediaType";
pub const WIN_QUALITY: &str = "dmPrintQuality";

/// "720x720" for a resolution; "720 dpi" / "720 × 360 dpi" as shown.
fn res_value(x: i32, y: i32) -> String {
    format!("{x}x{y}")
}

fn res_label(x: i32, y: i32) -> String {
    if x == y {
        format!("{x} dpi")
    } else {
        format!("{x} × {y} dpi")
    }
}

/// A saved quality value back as (x, y).
pub fn parse_res(v: &str) -> Option<(i16, i16)> {
    let (x, y) = v.split_once('x')?;
    Some((x.parse().ok()?, y.parse().ok()?))
}

/// The Windows driver's paper types and resolutions as settings. `current`
/// is the DEVMODE a job starts from (the one saved from the driver's
/// window, or the printer's default).
pub fn build_windows(
    caps: &opendtf_win::driver::Caps,
    current: Option<&opendtf_win::driver::DevMode>,
) -> DriverOptions {
    let current = current.or(caps.current.as_ref());
    let mut options = Vec::new();
    if caps.media.len() >= 2 {
        options.push(DriverOption {
            key: WIN_MEDIA.into(),
            label: Role::PaperType.label().into(),
            choices: caps
                .media
                .iter()
                .map(|(c, n)| Choice {
                    value: c.to_string(),
                    label: n.clone(),
                })
                .collect(),
            default: current.and_then(|d| d.media_type()).map(|v| v.to_string()),
            role: Some(Role::PaperType),
            twins: Vec::new(),
        });
    }
    if caps.resolutions.len() >= 2 {
        options.push(DriverOption {
            key: WIN_QUALITY.into(),
            label: Role::Quality.label().into(),
            choices: caps
                .resolutions
                .iter()
                .map(|&(x, y)| Choice {
                    value: res_value(x, y),
                    label: res_label(x, y),
                })
                .collect(),
            default: current
                .and_then(|d| d.quality())
                .filter(|(x, y)| *x > 0 && *y > 0)
                .map(|(x, y)| res_value(x as i32, y as i32)),
            role: Some(Role::Quality),
            twins: Vec::new(),
        });
    }
    DriverOptions {
        label: "Windows driver".into(),
        driverless: false,
        windows: true,
        options,
    }
}

/// Read a Windows printer's paper types and resolutions.
pub fn read_windows(
    printer: &str,
    saved: Option<&opendtf_win::driver::DevMode>,
) -> Result<DriverOptions, String> {
    let caps = opendtf_win::driver::caps(printer).map_err(|e| e.to_string())?;
    Ok(build_windows(&caps, saved))
}

/// Read a printer's driver settings on this system.
pub fn read(
    printer: &str,
    saved_devmode: Option<&opendtf_win::driver::DevMode>,
) -> Result<DriverOptions, String> {
    if cfg!(windows) {
        read_windows(printer, saved_devmode)
    } else {
        read_cups(printer)
    }
}

/// The DEVMODE a Windows job uses: the saved one (or the printer's
/// default when only paper type or quality changed) with those two set.
/// `None` when nothing was changed.
pub fn win_devmode(
    saved: &BTreeMap<String, String>,
    devmode: Option<opendtf_win::driver::DevMode>,
    default: impl FnOnce() -> Option<opendtf_win::driver::DevMode>,
) -> Option<opendtf_win::driver::DevMode> {
    let media = saved.get(WIN_MEDIA).and_then(|v| v.parse::<u32>().ok());
    let quality = saved.get(WIN_QUALITY).and_then(|v| parse_res(v));
    let mut d = match devmode {
        Some(d) => d,
        None if media.is_some() || quality.is_some() => default()?,
        None => return None,
    };
    if let Some(m) = media {
        d.set_media_type(m);
    }
    if let Some((x, y)) = quality {
        d.set_quality(x, y);
    }
    Some(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real ET-2800 queue's `lpoptions -l` (macOS, Epson driver), the
    /// lines used here.
    const ET2800_LPOPTIONS: &str = "\
EPIJ_PSrc/Page Setup: *2 3
EPIJ_Size/Paper Size: 1 *4 146 138 145 5 24 25 29 76 74 70 6 43
EPIJ_Medi/Media Type: 0 93 92 13 145 15 2 *12
EPIJ_Ink_/Grayscale: *1 0
EPIJ_Manu/Custom: *0
EPIJ_Qual/Print Quality: 308 311 303 309 304 305 *306 307
EPIJ_Hori/Mirror Image: *0 1
EPIJ_CMat/Color Settings: 0 1 *3
EPIJ_Brit/Brightness: -2 -1 *0 1 2
EPIJ_OSColMat/ColorMatching: *1 2
EPIJ_Bdls/Borderless: *0 1
EPIJ_exmg/Expansion: 0 1 *2
ColorModel/ColorModel: *RGB Mono
MediaType/MediaType: 0 93 92 13 145 15 2 *12
Resolution/Resolution: 180x180dpi *360x360dpi 720x720dpi
PageSize/Media Size: A4 *Letter EPOficio9 Legal Custom.WIDTHxHEIGHT
EPIJ_RmMg/Remove white borders: *0 1
EPIJ_Silt/Quiet Mode: *0 1 2
";

    /// The matching PPD lines (ISO Latin-1 file, `<2F>` escapes, other
    /// languages' lines, a preset that names choices outside OpenUI).
    const ET2800_PPD: &str = "\
*PPD-Adobe: \"4.3\"
*NickName: \"EPSON ET-2800 Series\"
*Manufacturer: \"EPSON\"
*APPrinterPreset Preset_0_1_3_0/Photo on Plain Paper <2F> Bright White Paper: \"
*EPIJ_Medi 0
*EPIJ_Qual 304
\"
*End
*OpenUI *EPIJ_Medi/Media Type: PickOne
*OrderDependency: 110 AnySetup *EPIJ_Medi
*DefaultEPIJ_Medi: 0
*EPIJ_Medi 0/Plain Paper <2F> Bright White Paper: \"\"
*EPIJ_Medi 93/Envelope: \"\"
*EPIJ_Medi 92/Ultra Premium Photo Paper Glossy: \"\"
*EPIJ_Medi 13/Premium Photo Paper Glossy: \"\"
*EPIJ_Medi 145/Photo Paper Glossy: \"\"
*EPIJ_Medi 15/Premium Photo Paper Semi-Gloss: \"\"
*EPIJ_Medi 2/Presentation Paper Matte: \"\"
*EPIJ_Medi 12/Premium Presentation Paper Matte: \"\"
*nl.Translation EPIJ_Medi/Afdrukmateriaal: \"\"
*nl.EPIJ_Medi 12/Premium Presentation papier mat: \"\"
*CloseUI: *EPIJ_Medi
*OpenUI *EPIJ_Qual/Print Quality: PickOne
*DefaultEPIJ_Qual: 303
*EPIJ_Qual 308/Draft: \"\"
*EPIJ_Qual 311/Draft-Vivid : \"\"
*EPIJ_Qual 303/Normal: \"\"
*EPIJ_Qual 309/Normal-Vivid: \"\"
*EPIJ_Qual 304/Fine: \"\"
*EPIJ_Qual 305/Quality: \"\"
*EPIJ_Qual 306/High Quality: \"\"
*EPIJ_Qual 307/Best Quality: \"\"
*CloseUI: *EPIJ_Qual
*OpenUI *EPIJ_Hori/Mirror Image: PickOne
*EPIJ_Hori 0/Off: \"\"
*EPIJ_Hori 1/On: \"\"
*CloseUI: *EPIJ_Hori
*OpenUI *EPIJ_CMat/Color Settings: PickOne
*DefaultEPIJ_CMat: 0
*EPIJ_CMat 0/Manual Settings: \"\"
*EPIJ_CMat 1/Fix Photo: \"\"
*EPIJ_CMat 3/Off (No Color Adjustment): \"\"
*CloseUI: *EPIJ_CMat
*OpenUI *EPIJ_OSColMat/ColorMatching: PickOne
*EPIJ_OSColMat 1/Vendor Color Matching: \"\"
*EPIJ_OSColMat 2/ColorSync Matching: \"\"
*CloseUI: *EPIJ_OSColMat
*OpenUI *EPIJ_Ink_/Grayscale: PickOne
*EPIJ_Ink_ 1/Off: \"\"
*EPIJ_Ink_ 0/On: \"\"
*CloseUI: *EPIJ_Ink_
*OpenUI *ColorModel/ColorModel: PickOne
*ColorModel RGB/RGB: \"<</cupsColorSpace 1>>setpagedevice\"
*ColorModel Mono/Gray: \"<</cupsColorSpace 1>>setpagedevice\"
*CloseUI: *ColorModel
*OpenUI *MediaType/MediaType: PickOne
*MediaType 0/Plain Paper <2F> Bright White Paper: \"\"
*MediaType 12/Premium Presentation Paper Matte: \"\"
*CloseUI: *MediaType
*OpenUI *Resolution/Resolution: PickOne
*Resolution 180x180dpi/180x180dpi: \"<</HWResolution[180 180]>>setpagedevice\"
*Resolution 360x360dpi/360x360dpi: \"<</HWResolution[360 360]>>setpagedevice\"
*Resolution 720x720dpi/720x720dpi: \"<</HWResolution[720 720]>>setpagedevice\"
*CloseUI: *Resolution
*OpenUI *EPIJ_Silt/Quiet Mode: PickOne
*EPIJ_Silt 0/Off: \"\"
*EPIJ_Silt 1/On: \"\"
*EPIJ_Silt 2/Auto: \"\"
*CloseUI: *EPIJ_Silt
";

    fn epson() -> DriverOptions {
        build_cups(
            &parse_lpoptions_l(ET2800_LPOPTIONS),
            Some(&parse_ppd(ET2800_PPD)),
        )
    }

    #[test]
    fn lpoptions_lines_give_keys_choices_and_defaults() {
        let r = parse_lpoptions_l(ET2800_LPOPTIONS);
        let medi = r.iter().find(|o| o.key == "EPIJ_Medi").unwrap();
        assert_eq!(medi.label, "Media Type");
        assert_eq!(
            medi.choices,
            ["0", "93", "92", "13", "145", "15", "2", "12"]
        );
        assert_eq!(medi.default.as_deref(), Some("12"));
        let size = r.iter().find(|o| o.key == "PageSize").unwrap();
        assert!(!size.choices.iter().any(|c| c.starts_with("Custom.")));
        // A line without a label.
        let bare = parse_lpoptions_l("Duplex: *None DuplexNoTumble\nnot an option\n");
        assert_eq!(bare.len(), 1);
        assert_eq!(bare[0].label, "Duplex");
    }

    #[test]
    fn ppd_names_choices_inside_their_openui_only() {
        let p = parse_ppd(ET2800_PPD);
        assert_eq!(p.manufacturer, "EPSON");
        assert!(!p.driverless);
        let (label, cs) = &p.options["EPIJ_CMat"];
        assert_eq!(label, "Color Settings");
        assert_eq!(
            cs,
            &[
                ("0".to_string(), "Manual Settings".to_string()),
                ("1".to_string(), "Fix Photo".to_string()),
                ("3".to_string(), "Off (No Color Adjustment)".to_string()),
            ]
        );
        let (_, medi) = &p.options["EPIJ_Medi"];
        assert_eq!(
            medi.len(),
            8,
            "the preset and the Dutch line aren't choices"
        );
        assert_eq!(medi[0].1, "Plain Paper / Bright White Paper");
        assert!(medi.contains(&("12".into(), "Premium Presentation Paper Matte".into())));
        let (_, qual) = &p.options["EPIJ_Qual"];
        assert!(qual.contains(&("306".into(), "High Quality".into())));
        assert!(qual.contains(&("311".into(), "Draft-Vivid".into())));
    }

    #[test]
    fn hex_escapes_and_latin1_decode() {
        assert_eq!(ppd_unescape("8<2E>5 x 13 in"), "8.5 x 13 in");
        assert_eq!(ppd_unescape("a <b> c"), "a <b> c");
        assert_eq!(ppd_text(b"Caf\xe9"), "Café");
        assert_eq!(ppd_text("Café".as_bytes()), "Café");
    }

    #[test]
    fn the_epson_shows_its_three_settings_first_by_its_names() {
        let d = epson();
        assert_eq!(d.label, "Epson driver");
        assert!(!d.driverless && !d.windows);
        let paper = d.role(Role::PaperType).unwrap();
        assert_eq!(paper.key, "EPIJ_Medi");
        assert_eq!(paper.twins, ["MediaType"], "kept in step, hidden");
        assert_eq!(
            paper.choice("12").unwrap().label,
            "Premium Presentation Paper Matte"
        );
        assert_eq!(paper.default.as_deref(), Some("12"));
        let q = d.role(Role::Quality).unwrap();
        assert_eq!(q.key, "EPIJ_Qual");
        assert_eq!(q.choice("306").unwrap().label, "High Quality");
        let c = d.role(Role::ColorAdjust).unwrap();
        assert_eq!(c.key, "EPIJ_CMat");
        assert_eq!(c.label, "Color Settings");
        let keys: Vec<&str> = d.options.iter().map(|o| o.key.as_str()).collect();
        assert_eq!(&keys[..3], ["EPIJ_Medi", "EPIJ_Qual", "EPIJ_CMat"]);
        // The rest, as the driver lists them; Resolution stays there.
        let others: Vec<&str> = d.others().map(|o| o.key.as_str()).collect();
        assert_eq!(
            others,
            [
                "EPIJ_Ink_",
                "EPIJ_Brit",
                "EPIJ_OSColMat",
                "ColorModel",
                "Resolution",
                "EPIJ_Silt"
            ]
        );
    }

    #[test]
    fn mirror_paper_size_and_borderless_are_hidden() {
        let d = epson();
        for k in [
            "EPIJ_Hori",
            "EPIJ_Size",
            "EPIJ_PSrc",
            "EPIJ_Bdls",
            "EPIJ_exmg",
            "EPIJ_RmMg",
            "PageSize",
            "MediaType",
            "EPIJ_Manu",
        ] {
            assert!(d.get(k).is_none(), "{k} shows");
        }
        assert!(hidden("EPIJ_Hori", "Mirror Image"));
        assert!(hidden("CNIJFlip", "Flip Horizontal"));
        assert!(hidden("mirror", ""));
        assert!(!hidden("EPIJ_Qual", "Print Quality"));
    }

    #[test]
    fn color_adjustment_on_or_off() {
        let d = epson();
        let mut saved = BTreeMap::new();
        // The queue's default is 3, Off (No Color Adjustment).
        assert_eq!(d.color_adjust_on(&saved), Some(false));
        d.set(&mut saved, "EPIJ_CMat", "0");
        assert_eq!(d.color_adjust_on(&saved), Some(true), "Manual Settings");
        d.set(&mut saved, "EPIJ_CMat", "1");
        assert_eq!(d.color_adjust_on(&saved), Some(true), "Fix Photo");
        // No color option at all: unknown, no warning.
        let air = build_cups(&parse_lpoptions_l(AIRPRINT), None);
        assert_eq!(air.color_adjust_on(&saved), None);
        assert!(off_choice("Off (No Color Adjustment)"));
        assert!(off_choice("None"));
        assert!(!off_choice("Vendor Color Matching"));
        assert!(!off_choice("Office"), "a word, not letters");
    }

    #[test]
    fn only_changes_are_saved_and_twins_follow() {
        let d = epson();
        let mut saved = BTreeMap::new();
        d.set(&mut saved, "EPIJ_Medi", "13");
        assert_eq!(saved["EPIJ_Medi"], "13");
        assert_eq!(saved["MediaType"], "13");
        // Back to the printer's default: nothing saved.
        d.set(&mut saved, "EPIJ_Medi", "12");
        assert!(saved.is_empty());
        // A choice the driver doesn't have, or a hidden option: ignored.
        d.set(&mut saved, "EPIJ_Qual", "999");
        d.set(&mut saved, "EPIJ_Hori", "1");
        assert!(saved.is_empty());
        d.set(&mut saved, "EPIJ_Qual", "307");
        assert_eq!(
            lp_options(&saved),
            ["EPIJ_Qual=307"],
            "sent with every print"
        );
    }

    const AIRPRINT: &str = "\
PageSize/Media Size: *Letter Legal A4 Custom.WIDTHxHEIGHT
MediaType/Media Type: *stationery photographic photographic-glossy photographic-matte
ColorModel/Color Mode: Gray *RGB
cupsPrintQuality/Quality: Draft *Normal High
Duplex/2-Sided Printing: *None DuplexNoTumble DuplexTumble
";

    #[test]
    fn airprint_shows_only_quality_and_paper_type_with_ipp_names() {
        let d = build_cups(&parse_lpoptions_l(AIRPRINT), None);
        assert!(d.driverless);
        assert_eq!(
            d.label,
            if cfg!(target_os = "macos") {
                "AirPrint"
            } else {
                "Driverless"
            }
        );
        let keys: Vec<&str> = d.options.iter().map(|o| o.key.as_str()).collect();
        assert_eq!(keys, ["MediaType", "cupsPrintQuality"]);
        let m = d.role(Role::PaperType).unwrap();
        assert_eq!(m.choice("stationery").unwrap().label, "Plain paper");
        assert_eq!(
            m.choice("photographic-glossy").unwrap().label,
            "Glossy photo paper"
        );
        let q = d.role(Role::Quality).unwrap();
        assert_eq!(q.default.as_deref(), Some("Normal"));
        assert_eq!(q.choice("High").unwrap().label, "High");
        assert_eq!(d.others().count(), 0, "no Show all…");
        // A generated AirPrint PPD reads as driverless too.
        let p = parse_ppd("*NickName: \"Canon G3070 series-AirPrint\"\n*APAirPrint: True\n");
        assert!(p.driverless);
        assert!(build_cups(&parse_lpoptions_l(AIRPRINT), Some(&p)).driverless);
        // Names when a key is its own label.
        assert_eq!(key_name("ColorModel"), "Color mode");
        assert_eq!(ipp_name("ColorModel", "Gray"), "Grayscale");
        assert_eq!(ipp_name("MediaType", "envelope-plain"), "Envelope plain");
    }

    #[test]
    fn lp_options_skip_what_isnt_a_plain_setting() {
        let mut saved = BTreeMap::new();
        saved.insert("EPIJ_CMat".to_string(), "3".to_string());
        saved.insert("PageSize".to_string(), "A4".to_string());
        saved.insert("bad key".to_string(), "1".to_string());
        saved.insert("-d".to_string(), "x".to_string());
        saved.insert("Ok".to_string(), "a b".to_string());
        saved.insert(WIN_MEDIA.to_string(), "259".to_string());
        assert_eq!(lp_options(&saved), ["EPIJ_CMat=3"]);
    }

    #[test]
    fn ppd_paths_refuse_odd_queue_names() {
        assert!(ppd_path("EPSON_ET_2800_Series").is_some());
        assert!(ppd_path("../etc/passwd").is_none());
        assert!(ppd_path("a/b").is_none());
        assert!(ppd_path("").is_none());
    }

    fn devmode() -> opendtf_win::driver::DevMode {
        let mut b = vec![0u8; opendtf_win::driver::DEVMODEW_SIZE];
        b[68..70].copy_from_slice(&(opendtf_win::driver::DEVMODEW_SIZE as u16).to_le_bytes());
        let mut d = opendtf_win::driver::DevMode::from_bytes(b).unwrap();
        d.set_media_type(2);
        d.set_quality(360, 360);
        d
    }

    #[test]
    fn windows_paper_types_and_resolutions_as_settings() {
        let caps = opendtf_win::driver::Caps {
            media: vec![
                (1, "Plain paper".into()),
                (2, "Epson Premium Presentation Matte".into()),
            ],
            resolutions: vec![(360, 360), (720, 720), (1440, 720)],
            current: Some(devmode()),
        };
        let d = build_windows(&caps, None);
        assert!(d.windows);
        let m = d.role(Role::PaperType).unwrap();
        assert_eq!(m.default.as_deref(), Some("2"));
        assert_eq!(m.label, "Paper type");
        let q = d.role(Role::Quality).unwrap();
        assert_eq!(q.default.as_deref(), Some("360x360"));
        assert_eq!(q.choice("1440x720").unwrap().label, "1440 × 720 dpi");
        assert_eq!(d.color_adjust_on(&BTreeMap::new()), None);
        // One resolution or paper type: nothing to choose.
        let one = opendtf_win::driver::Caps {
            media: vec![(1, "Plain".into())],
            resolutions: vec![(600, 600)],
            current: None,
        };
        assert!(build_windows(&one, None).options.is_empty());
    }

    #[test]
    fn a_windows_job_starts_from_the_saved_devmode_with_changes() {
        let mut saved = BTreeMap::new();
        assert_eq!(win_devmode(&saved, None, || panic!("not needed")), None);
        saved.insert(WIN_MEDIA.to_string(), "7".to_string());
        saved.insert(WIN_QUALITY.to_string(), "720x720".to_string());
        let d = win_devmode(&saved, None, || Some(devmode())).unwrap();
        assert_eq!(d.media_type(), Some(7));
        assert_eq!(d.quality(), Some((720, 720)));
        let kept = win_devmode(&BTreeMap::new(), Some(devmode()), || None).unwrap();
        assert_eq!(kept.media_type(), Some(2));
        assert_eq!(parse_res("1440x720"), Some((1440, 720)));
        assert_eq!(parse_res("high"), None);
    }

    /// Reads this Mac's real Epson queue, if it's there (changes nothing).
    #[test]
    fn the_real_et2800_queue_reads_if_present() {
        if cfg!(windows) {
            return;
        }
        let q = "EPSON_ET_2800_Series";
        let Ok(d) = read_cups(q) else {
            eprintln!("no {q}: skipped");
            return;
        };
        if d.options.is_empty() {
            eprintln!("{q} lists nothing: skipped");
            return;
        }
        eprintln!(
            "{}: {:?}",
            d.label,
            d.options
                .iter()
                .map(|o| (&o.key, &o.label, o.role, o.default.as_deref()))
                .collect::<Vec<_>>()
        );
        assert!(d.get("EPIJ_Hori").is_none());
        if d.role(Role::PaperType)
            .is_some_and(|o| o.key == "EPIJ_Medi")
        {
            assert_eq!(d.label, "Epson driver");
            assert_eq!(d.role(Role::ColorAdjust).unwrap().key, "EPIJ_CMat");
        }
    }
}
