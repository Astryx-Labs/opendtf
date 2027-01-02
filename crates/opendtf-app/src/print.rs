//! Printing a sheet through the direct USB driver.
//!
//! The same pipeline as `opendtf print-weave` (the CLI's `print_weave`), fed
//! from the canvas instead of a test pattern:
//!
//! canvas items → one layer-A job for the whole sheet ([`compose_sheet`]) →
//! white registration shift → 8-pass weave geometry → [`Plan`] (checked
//! against the calibrated carriage travel and the feed limits) →
//! `Printer::print_stream` on a worker thread ([`start`]), which encodes the
//! pass buffers as it prints (only a handful are ever in memory, so the
//! sheet length is limited by the film, not by RAM for pass buffers).
//!
//! Memory for long sheets: the composed layer-A job itself stays in memory
//! (5 channels × 2 bits at 720 × 1440 dpi = 1.8 bytes per device pixel). A
//! 13" × 159" sheet is 9 360 × 228 960 px → 2 340 bytes per channel row,
//! 11 700 per row, **≈ 2.68 GB**. Before streaming, the pass buffers of such
//! a sheet were another ≈ 41 GB (≈ 5 700 passes × 7.2 MB, normal white).
//! The RIP of an item streams its bands and needs ≈ 4 bytes per device pixel
//! at its peak (the white plane, its own job, a few bands); items are RIPped
//! a few at a time, as cores and memory allow ([`RIP_JOBS_MAX`],
//! [`rip_budget`]). Making the compositor banded would need the weaver to
//! read rows from a band source instead of one `Job` slice (it needs
//! ≈ 1 450 rows around each pass); see [`sheet_max_bytes`].
//!
//! Everything up to the plan is pure and runs without a printer; only
//! [`start`] touches USB, and it opens the device for the job and closes it
//! when the job ends.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use image::RgbaImage;
use opendtf_protocol::job::{DEFAULT_WHITE_SHIFT_ROWS, Job, JobHeader, shift_channel_up};
use opendtf_protocol::motion::{Y_MAX_PASS_FEED_STEPS, Y_STEPS_PER_MM, print_limits};
use opendtf_protocol::pass::Pass;
use opendtf_protocol::pass::PrintSpeed;
use opendtf_protocol::profile::PrinterProfile;
use opendtf_protocol::weave::{self, PrintDirection, WeaveParams, WeaveStep, WhiteVolume};
use opendtf_rip::job::build_job;
pub use opendtf_usb::control::{JobControl, Phase};

use crate::render::{Settings, job_options};

/// Device grid: 720 dpi across the film, 1440 dpi along it (the default
/// mode's; a job's own rows follow its [`PrintMode`]).
pub const DPI_X: u32 = 720;
#[cfg(test)]
pub const DPI_Y: u32 = 1440;

use opendtf_protocol::mode::PrintMode;

/// Rows the white layer is moved up in `mode`: the calibrated 12 rows at
/// 1440 (0.21 mm), the same distance at 1080 (9 rows).
pub fn white_shift_rows(mode: PrintMode) -> u32 {
    DEFAULT_WHITE_SHIFT_ROWS * mode.dpi_y / 1440
}

/// The print mode a composed sheet was made for (from its header).
fn mode_of(h: &JobHeader) -> PrintMode {
    opendtf_protocol::mode::ALL
        .into_iter()
        .find(|m| m.dpi_y == h.dpi_y)
        .unwrap_or_default()
        .with_drops(if h.vsd == 1 { 3 } else { 2 })
}
/// Layer-A channels, wire order K C M Y W.
pub const CHANNELS: u32 = 5;
const W: u32 = 4;
/// Measured on the printer 2026-12-18: about 0.35 s per pass.
pub const SECS_PER_PASS: f64 = 0.35;
/// Job start, head set-up pause, seek and park around the passes.
pub const SETUP_SECS: f64 = 12.0;
/// Unidirectional printing takes this much longer per pass (CAPTURE009
/// §2.1: 0.728–0.737 s vs 0.415 s arm to arm, 36.0 vs 20.7 s per job).
pub const UNI_FACTOR: f64 = 1.75;

/// Seconds per pass in a print direction at High.
#[cfg(test)]
pub fn secs_per_pass(direction: PrintDirection) -> f64 {
    secs_per_pass_at(direction, PrintSpeed::High)
}

/// How much longer a pass takes at a slower speed, from the vendor's pass
/// times (CAPTURE012 §3, bidirectional 0.40 / 0.54 / 0.78 s; CAPTURE011,
/// unidirectional 0.75 / 0.87 / 1.09 s).
pub fn speed_factor(direction: PrintDirection, speed: PrintSpeed) -> f64 {
    match (direction, speed) {
        (_, PrintSpeed::High) => 1.0,
        (PrintDirection::Bidirectional, PrintSpeed::Medium) => 0.540 / 0.398,
        (PrintDirection::Bidirectional, PrintSpeed::Low) => 0.777 / 0.398,
        (PrintDirection::Unidirectional, PrintSpeed::Medium) => 0.87 / 0.74,
        (PrintDirection::Unidirectional, PrintSpeed::Low) => 1.09 / 0.74,
    }
}

/// Seconds per pass in a print direction at a print speed.
pub fn secs_per_pass_at(direction: PrintDirection, speed: PrintSpeed) -> f64 {
    let base = match direction {
        PrintDirection::Bidirectional => SECS_PER_PASS,
        PrintDirection::Unidirectional => SECS_PER_PASS * UNI_FACTOR,
    };
    base * speed_factor(direction, speed)
}

/// A head clean during the print (park, cap, clean, uncap): ≈ 45 s.
pub const CLEAN_DURING_PRINT_SECS: f64 = 45.0;

/// "Clean during long prints" choices, printed passes (0 = off).
pub const CLEAN_EVERY_CHOICES: [u32; 4] = [0, 400, 800, 1600];

/// The default: Colorbox's 800 (live-tested 2026-12-20: it cleaned at a safe point
/// and the print stayed in register).
pub const DEFAULT_CLEAN_EVERY_PASSES: u32 = 800;

/// Save the pass counter during a print at least this often (passes), so a
/// crash loses little.
pub const SAVE_COUNTER_EVERY: u32 = 25;

/// The head cleans a print of `passes` passes gets, with `since` passes
/// already printed since the last clean and a clean every `every` passes
/// (0 = off): how many, and roughly after which pass the first one comes.
/// Approximate: the driver cleans at the next home-side pass (or a nearby
/// gang-sheet gap), never after the last pass.
pub fn cleans_during(passes: usize, since: u32, every: u32) -> (usize, Option<usize>) {
    if every == 0 || passes == 0 {
        return (0, None);
    }
    let first = every.saturating_sub(since).max(1) as usize;
    if first >= passes {
        return (0, None);
    }
    let n = 1 + (passes - 1 - first) / every as usize;
    (n, Some(first))
}
/// Physical memory assumed when the OS doesn't report it.
const ASSUMED_RAM: u64 = 8 << 30;

/// Refuse to even allocate a sheet job above this: a quarter of the
/// computer's RAM (2 GB on an 8 GB machine: a 13 in sheet ≈ 3 m long), so
/// the sheet, the RIP and the app fit without swapping. Never below 1 GB.
pub fn sheet_max_bytes() -> u64 {
    let ram = opendtf_rip::par::physical_memory().unwrap_or(ASSUMED_RAM);
    (ram / 4).max(1 << 30)
}

/// Items RIPped at once at most (each RIP is itself multi-threaded).
const RIP_JOBS_MAX: usize = 4;

/// Memory the item RIPs running at once may take together: another quarter
/// of RAM. One item always runs, whatever its size.
fn rip_budget() -> u64 {
    opendtf_rip::par::physical_memory().unwrap_or(ASSUMED_RAM) / 4
}

/// Peak memory of `build_job` for an item (≈ 4 bytes per device pixel plus
/// its bands), with the job it returns.
fn rip_bytes(it: &SheetItem, mode: PrintMode) -> u64 {
    let px = (mm_px(it.w_mm, DPI_X).max(1) * mm_px(it.h_mm, mode.dpi_y).max(1)) as u64;
    px * 4 + (64 << 20)
}

/// RIP one item at its size (resampled to its box first, see [`fit_image`]).
fn rip_item(it: &SheetItem, mode: PrintMode) -> Vec<u8> {
    let mut opt = job_options(&it.settings, DPI_X, mode.dpi_y);
    opt.passes = mode.passes;
    opt.width_mm = it.w_mm;
    let img = fit_image(&it.image, it.w_mm, it.h_mm);
    build_job(&img, &opt)
}

/// One artwork placed on the sheet, with the settings it renders with.
#[derive(Clone)]
pub struct SheetItem {
    pub image: Arc<RgbaImage>,
    pub x_mm: f32,
    pub y_mm: f32,
    pub w_mm: f32,
    /// The printed height. Equals the image's proportions unless the item
    /// is sized freeform and its artwork isn't stretched to fit yet; then
    /// [`fit_image`] stretches it for the job.
    pub h_mm: f32,
    pub settings: Settings,
    /// Shown in a blocker that names the item ("" when it has no name).
    pub name: String,
}

/// `img` with `w_mm × h_mm` proportions (resampled when they differ by
/// more than 0.2 %).
pub fn fit_image(img: &Arc<RgbaImage>, w_mm: f32, h_mm: f32) -> Arc<RgbaImage> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 || w_mm <= 0.0 || h_mm <= 0.0 {
        return img.clone();
    }
    let want = h_mm / w_mm;
    let have = h as f32 / w as f32;
    if (want / have - 1.0).abs() < 2e-3 {
        return img.clone();
    }
    Arc::new(opendtf_rip::edit::stretch(img, want / have))
}

/// The film's orientation, verified on the printer 2026-12-18: a job prints
/// the right way round as seen from the print side, job column 0 at the
/// carriage's home end. The sheet's left edge is at the home end and each
/// item keeps its place across the sheet (as Colorbox lays it out). Mirror
/// flips each design in its own box (see [`compose_sheet_with`]), so the
/// transfer, pressed face-down, reads correctly on the garment.
///
/// Which side of the canvas is at the carriage's home end (where the
/// reachable print width is measured from): always the left.
pub fn home_side() -> &'static str {
    "left"
}

fn mm_px(mm: f32, dpi: u32) -> i64 {
    (mm as f64 / 25.4 * dpi as f64).round() as i64
}

/// Device-pixel size of an item, computed exactly as `build_job` does.
fn item_px(img: &RgbaImage, w_mm: f32, mode: PrintMode) -> (u32, u32) {
    let w = ((w_mm / 25.4) * DPI_X as f32).round().max(1.0) as u32;
    let h_in = w_mm / 25.4 * img.height() as f32 / img.width() as f32;
    (w, (h_in * mode.dpi_y as f32).round().max(1.0) as u32)
}

/// The composited sheet: a layer-A job (no white shift yet).
pub struct SheetJob {
    pub header: JobHeader,
    pub data: Vec<u8>,
    /// Each design mirrored in its own box (see [`compose_sheet_with`]).
    #[allow(dead_code)]
    pub mirror: bool,
    /// Job columns from the film's home end to the job's first column: the
    /// art keeps its place across the sheet (added to the print origin).
    pub left: u32,
    /// Each item's name and its first and last job column (on the whole
    /// sheet, after the mirror and any rotation), for the far-edge blocker.
    pub extents: Vec<(String, u32, u32)>,
    /// Designs whose ink runs past an edge of the film, with how far (in
    /// 720-dpi columns): that ink is clipped, never printed.
    pub overruns: Vec<(String, u32)>,
}

/// Composite every item at its sheet position into one job.
///
/// Leading and trailing empty rows are cropped and [`DEFAULT_WHITE_SHIFT_ROWS`]
/// empty rows are put on top, so the white shift has room and nothing is lost.
/// The job is as wide as the furthest job column any item covers.
#[cfg(test)]
pub fn compose_sheet(items: &[SheetItem], roll_mm: f32, mirror: bool) -> Result<SheetJob, String> {
    compose_sheet_with(items, roll_mm, mirror, false, PrintMode::default())
}

/// [`compose_sheet`] for a printer whose frame is turned half a turn
/// (`rotate`): each item is also turned in its own box (its columns
/// reversed in place, on top of the Mirror, and the rows printed
/// bottom-first), while the layout keeps the sheet's left edge at the film's
/// home end.
pub fn compose_sheet_with(
    items: &[SheetItem],
    roll_mm: f32,
    mirror: bool,
    rotate: bool,
    mode: PrintMode,
) -> Result<SheetJob, String> {
    // Each design is mirrored in its own box (as Colorbox does): the layout
    // stays as on screen, the sheet's left edge at the film's home end.
    let flip = mirror ^ rotate;
    if items.is_empty() {
        return Err("The sheet is empty: add artwork first.".into());
    }
    let sheet_w = mm_px(roll_mm, DPI_X).max(1) as u32;
    // Geometry: rows spanned and the widest job column.
    let mut top = i64::MAX;
    let mut bottom = 0i64;
    let mut width = 0u32;
    // Like Colorbox, the job is cropped to the artwork across the film too:
    // where items sit left/right on the canvas doesn't add carriage travel,
    // only their spacing relative to each other is kept (2026-12-18: a
    // 12.5 in photo placed 0.24 in in from the edge needed 13 605 counts).
    let mut left = u32::MAX;
    let mut extents = Vec::new();
    for it in items {
        if it.image.width() == 0 || it.image.height() == 0 {
            continue;
        }
        let img = fit_image(&it.image, it.w_mm, it.h_mm);
        let (w, h) = item_px(&img, it.w_mm, mode);
        // Never moved to fit: what hangs past an edge is clipped there.
        let (x0, y0) = (mm_px(it.x_mm, DPI_X), mm_px(it.y_mm, mode.dpi_y).max(0));
        top = top.min(y0);
        bottom = bottom.max(y0 + h as i64);
        let x1 = (x0 + w as i64).min(sheet_w as i64);
        let x0 = x0.max(0);
        if x0 < x1 {
            let (a, b) = (x0 as u32, (x1 - 1) as u32);
            width = width.max(a.max(b) + 1);
            left = left.min(a.min(b));
            extents.push((it.name.clone(), a.min(b), a.max(b)));
        }
    }
    let left = if left == u32::MAX { 0 } else { left };
    let width = width.saturating_sub(left);
    if width == 0 || bottom <= top {
        return Err("Nothing on the sheet is inside the roll.".into());
    }
    let rows = (bottom - top) as u32;
    let row_bytes = JobHeader::row_bytes_for(width, 2);
    let stride = (row_bytes * CHANNELS) as usize;
    let bytes = stride as u64 * rows as u64;
    let max = sheet_max_bytes();
    if bytes > max {
        return Err(format!(
            "The sheet is too long for this computer's memory: its print job would \
             need {:.1} GB, and OpenDTF uses at most {:.1} GB (a quarter of the RAM). \
             Print it as shorter sheets.",
            bytes as f64 / 1e9,
            max as f64 / 1e9
        ));
    }
    let mut data = vec![0u8; bytes as usize];
    let mut overruns: Vec<(String, u32)> = Vec::new();

    // Place one item's job on the sheet. Ink outside the film (columns < 0
    // or ≥ the roll width) is clipped and counted, never printed.
    let mut place = |it: &SheetItem, bytes: &[u8]| -> Result<(), String> {
        let job = Job::parse(bytes).map_err(|e| e.to_string())?;
        let (x0, y0) = (mm_px(it.x_mm, DPI_X), mm_px(it.y_mm, mode.dpi_y).max(0));
        let mut over = 0i64;
        let dy = (y0 - top) as u32;
        for y in 0..job.header.rows {
            let sy = dy + y;
            if sy >= rows {
                break;
            }
            for c in 0..CHANNELS {
                let src = job.row(c, y);
                let at = sy as usize * stride + (c * row_bytes) as usize;
                let dst = &mut data[at..at + row_bytes as usize];
                for (bi, &byte) in src.iter().enumerate() {
                    if byte == 0 {
                        continue;
                    }
                    for k in 0..4u32 {
                        let v = (byte >> (6 - 2 * k)) & 3;
                        let x = bi as u32 * 4 + k;
                        if v == 0 || x >= job.header.width_px {
                            continue;
                        }
                        let x = if flip { job.header.width_px - 1 - x } else { x };
                        let sx = x0 + x as i64;
                        if sx >= sheet_w as i64 {
                            over = over.max(sx - sheet_w as i64 + 1);
                            continue;
                        }
                        if sx < 0 {
                            over = over.max(-sx);
                            continue;
                        }
                        let jx = sx as u32;
                        if jx < left || jx - left >= width {
                            continue;
                        }
                        let jx = jx - left;
                        let (b, sh) = ((jx / 4) as usize, 6 - 2 * (jx % 4));
                        dst[b] = (dst[b] & !(3 << sh)) | (v << sh);
                    }
                }
            }
        }
        if over > 0 {
            let name = if it.name.is_empty() {
                "The artwork".to_string()
            } else {
                format!("“{}”", it.name)
            };
            overruns.push((name, over as u32));
        }
        Ok(())
    };

    // RIP a few items at once, ahead of the one being placed, as cores and
    // memory allow; place them in item order (later items overwrite earlier
    // ones where they overlap, as before).
    let todo: Vec<&SheetItem> = items
        .iter()
        .filter(|it| it.image.width() > 0 && it.image.height() > 0)
        .collect();
    let (jobs_max, budget) = (
        opendtf_rip::par::threads().clamp(1, RIP_JOBS_MAX),
        rip_budget(),
    );
    std::thread::scope(|s| -> Result<(), String> {
        let mut running = std::collections::VecDeque::new();
        let (mut next, mut in_use) = (0, 0u64);
        loop {
            while next < todo.len() && running.len() < jobs_max {
                let it = todo[next];
                let need = rip_bytes(it, mode);
                if !running.is_empty() && in_use + need > budget {
                    break;
                }
                in_use += need;
                running.push_back((it, need, s.spawn(move || rip_item(it, mode))));
                next += 1;
            }
            let Some((it, need, rip)) = running.pop_front() else {
                return Ok(());
            };
            // A panic in a RIP carries on in this thread, as if it ran here.
            let bytes = rip.join().unwrap_or_else(|p| std::panic::resume_unwind(p));
            place(it, &bytes)?;
            drop(bytes);
            in_use -= need;
        }
    })?;

    // Crop to the inked rows, then pad the top for the white shift.
    let inked = |y: usize| data[y * stride..(y + 1) * stride].iter().any(|&b| b != 0);
    let Some(first) = (0..rows as usize).find(|&y| inked(y)) else {
        return Err(
            "Nothing on the sheet would print (the artwork is fully transparent). \
             Empty jobs are refused: they hang the printer."
                .into(),
        );
    };
    let last = (0..rows as usize)
        .rev()
        .find(|&y| inked(y))
        .unwrap_or(first);
    let pad = white_shift_rows(mode) as usize;
    let new_rows = last - first + 1 + pad;
    if new_rows * stride > data.len() {
        data.resize(new_rows * stride, 0);
    }
    data.copy_within(first * stride..(last + 1) * stride, pad * stride);
    data[..pad * stride].fill(0);
    data.truncate(new_rows * stride);
    data.shrink_to_fit();

    let header = JobHeader {
        dpi_x: DPI_X,
        dpi_y: mode.dpi_y,
        row_bytes,
        rows: new_rows as u32,
        width_px: width,
        width_m: (width as f64 / DPI_X as f64 * 0.0254) as f32,
        channels: CHANNELS,
        bits: 2,
        passes: mode.passes,
        vsd: mode.vsd() as u32,
    };
    Ok(SheetJob {
        header,
        data,
        mirror,
        left,
        extents,
        overruns,
    })
}

/// For a printer whose frame is turned half a turn (`[film] image_rotation
/// = 180`): the inked rows in reverse order, so the sheet prints
/// bottom-first. With [`compose_sheet_with`]'s `rotate` (each item's columns
/// reversed in its own box) every design comes out turned half a turn in
/// place, the layout's left edge still at the home end. The white-shift
/// padding stays at the top (it's the printer's, not the art's).
pub fn rows_bottom_first(sheet: &mut SheetJob) {
    let h = sheet.header;
    let pad = white_shift_rows(mode_of(&h)) as usize;
    let stride = h.row_bytes as usize * h.channels as usize;
    let rows = h.rows as usize;
    if rows <= pad || stride == 0 {
        return;
    }
    let art = &mut sheet.data[pad * stride..rows * stride];
    let n = rows - pad;
    for y in 0..n / 2 {
        let (a, b) = art.split_at_mut((n - 1 - y) * stride);
        a[y * stride..(y + 1) * stride].swap_with_slice(&mut b[..stride]);
    }
}

/// What a print will do, shown before anything moves.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub passes: usize,
    pub est_secs: f64,
    /// Film advanced during the job (sum of the weave feeds).
    pub film_mm: f64,
    /// Length of the printed area.
    pub print_mm: f64,
    /// Width of the job from the home end to its furthest inked column.
    pub ink_width_mm: f64,
    /// Lowest and highest carriage target of any pass (encoder counts).
    pub min_target: i32,
    pub max_target: i32,
    /// The carriage limit this plan was checked against: the printer's
    /// calibrated travel (`printer.toml`), never above 13 900.
    pub max_travel: i32,
    /// Peak memory while printing: the sheet job plus the few pass buffers
    /// alive at once (streamed, see `opendtf_usb::one_pass::PEAK_HOST_PASSES`).
    pub buffer_bytes: u64,
    /// Why this sheet can't print (printing is disabled), if so.
    pub blocker: Option<String>,
    pub warnings: Vec<String>,
    /// This job is the nozzle check, not a sheet.
    pub nozzle_check: bool,
    /// The two-way alignment test at this speed (a ready-made job like the
    /// nozzle check: no cut, never queued).
    pub align: Option<PrintSpeed>,
    /// The white choke test, printed around this inflation (a sheet-like
    /// job through the RIP; afterwards OpenDTF asks which block is cleanest).
    pub choke_test: Option<i32>,
    /// White ink volume the passes were woven with.
    pub white_volume: WhiteVolume,
    /// Feather (weave step) the passes were woven with.
    pub feather: WeaveStep,
    /// Print direction.
    pub direction: PrintDirection,
    /// Print speed.
    pub speed: PrintSpeed,
    /// Two-way alignment the home-ward passes fire with (encoder counts).
    pub home_adjust: i32,
    /// Cut the film after printing (feed 100 mm, cut, pull back 60 mm).
    pub auto_cut: bool,
    /// Feed this much blank film after printing (the job queue's gap
    /// between jobs), mm; 0 = none. Never together with `auto_cut`.
    pub gap_mm: f64,
    /// Drops in the composed job, by channel and size (ink estimate).
    pub drops: crate::cost::Drops,
    /// The print mode (resolution and passes).
    pub mode: PrintMode,
}

impl Plan {
    pub fn printable(&self) -> bool {
        self.blocker.is_none()
    }

    /// A plan for the headless scenes and tests.
    pub fn example(passes: usize) -> Self {
        Plan {
            passes,
            est_secs: passes as f64 * SECS_PER_PASS + SETUP_SECS,
            film_mm: 61.8,
            print_mm: 50.0,
            ink_width_mm: 65.0,
            min_target: 2_126,
            max_target: 6_380,
            max_travel: opendtf_protocol::motion::DEFAULT_MAX_TRAVEL,
            buffer_bytes: 360_000_000,
            blocker: None,
            warnings: Vec::new(),
            nozzle_check: false,
            align: None,
            choke_test: None,
            white_volume: WhiteVolume::Normal,
            feather: WeaveStep::Standard,
            direction: PrintDirection::Bidirectional,
            speed: PrintSpeed::High,
            home_adjust: 0,
            auto_cut: false,
            gap_mm: 0.0,
            drops: Default::default(),
            mode: PrintMode::default(),
        }
    }

    /// The weave these passes were made with.
    pub fn weave(&self) -> WeaveParams {
        WeaveParams::new(self.feather, self.white_volume, self.direction)
            .with_mode(self.mode)
            .with_speed(self.speed)
            .with_home_adjust(self.home_adjust)
    }

    /// Steps of the weave (16 with Fine or double white, else 40).
    pub fn step_rows(&self) -> i64 {
        self.weave().step_rows()
    }
}

/// The nozzle check as a ready-to-print job: one 6 880-column away pass
/// testing all 180 nozzles of every ink row (same as `opendtf nozzle-check`).
pub fn nozzle_check_job() -> Prepared {
    let (pass, buf) = opendtf_protocol::pass::nozzle_check();
    // The printer's own motion (the job code applies it too): Preflight
    // checks the targets it will really reach.
    let pass = pass.with_model(model());
    let plan = Plan {
        passes: 1,
        est_secs: SECS_PER_PASS + SETUP_SECS,
        film_mm: 0.0,
        print_mm: 25.4,
        ink_width_mm: 221.0,
        min_target: pass.pre_roll(),
        max_target: pass.run_out(),
        max_travel: PrinterProfile::load().0.effective_max_travel(),
        buffer_bytes: buf.len() as u64,
        blocker: None,
        warnings: Vec::new(),
        nozzle_check: true,
        align: None,
        choke_test: None,
        white_volume: WhiteVolume::Normal,
        feather: WeaveStep::Standard,
        direction: PrintDirection::Bidirectional,
        speed: PrintSpeed::High,
        home_adjust: 0,
        auto_cut: false,
        gap_mm: 0.0,
        drops: Default::default(),
        mode: PrintMode::default(),
    };
    Prepared {
        source: Source::Ready { bufs: vec![buf] },
        passes: vec![(0, pass)],
        feeds: vec![0],
        plan,
    }
}

/// The two-way alignment test at `speed` as a ready-to-print job: two passes
/// over the same band with no feed between
/// ([`opendtf_protocol::pass::align_test`]), the return pass at the current
/// setting `current`.
pub fn align_test_job(speed: PrintSpeed, current: i32) -> Prepared {
    let made = opendtf_protocol::pass::align_test(speed, current);
    let geometry: Vec<Pass> = made.iter().map(|m| m.0.with_model(model())).collect();
    let min = geometry.iter().map(Pass::pre_roll).min().unwrap_or(0);
    let max = geometry.iter().map(Pass::run_out).max().unwrap_or(0);
    let bytes: u64 = made.iter().map(|m| m.1.len() as u64).sum();
    let plan = Plan {
        passes: geometry.len(),
        est_secs: SECS_PER_PASS * geometry.len() as f64 + SETUP_SECS,
        film_mm: 0.0,
        print_mm: 21.0,
        ink_width_mm: geometry[0].columns() as f64 / opendtf_usb::jog::COUNTS_PER_MM,
        min_target: min,
        max_target: max,
        max_travel: PrinterProfile::load().0.effective_max_travel(),
        buffer_bytes: bytes,
        blocker: None,
        warnings: Vec::new(),
        nozzle_check: true,
        align: Some(speed),
        choke_test: None,
        white_volume: WhiteVolume::Normal,
        feather: WeaveStep::Standard,
        direction: PrintDirection::Bidirectional,
        speed,
        home_adjust: current,
        auto_cut: false,
        gap_mm: 0.0,
        drops: Default::default(),
        mode: PrintMode::default(),
    };
    Prepared {
        source: Source::Ready {
            bufs: made.into_iter().map(|m| m.1).collect(),
        },
        passes: geometry
            .iter()
            .enumerate()
            .map(|(i, g)| (i as u32, *g))
            .collect(),
        feeds: vec![0; geometry.len()],
        plan,
    }
}

/// Where the pass buffers come from when the job runs.
enum Source {
    /// A sheet: the weave re-encodes each pass while printing.
    Sheet {
        header: JobHeader,
        /// White shift already applied.
        data: Vec<u8>,
        volume: WeaveParams,
        origin: i32,
    },
    /// Ready-made passes (the nozzle check, the alignment test).
    Ready { bufs: Vec<Vec<u8>> },
    /// Blocked: nothing kept.
    None,
}

/// A sheet ready to print: the pass geometry (no buffers), feeds and plan.
pub struct Prepared {
    source: Source,
    /// Weave index n and geometry of every pass, in print order.
    pub passes: Vec<(u32, Pass)>,
    pub feeds: Vec<u32>,
    pub plan: Plan,
}

impl Prepared {
    /// Cut the film after printing (or not): updates the plan's time and
    /// film. Never for the nozzle check.
    pub fn set_auto_cut(&mut self, on: bool) {
        let on = on && !self.plan.nozzle_check && self.plan.printable();
        if on == self.plan.auto_cut {
            return;
        }
        let cut = opendtf_usb::cutter::CUT_SECS;
        let mm = opendtf_usb::cutter::CUT_NET_MM;
        let sign = if on { 1.0 } else { -1.0 };
        self.plan.est_secs += sign * cut;
        self.plan.film_mm += sign * mm;
        self.plan.auto_cut = on;
        if on {
            self.set_gap(0.0);
        }
    }

    /// Feed `mm` of blank film after printing (the queue's gap between
    /// jobs; 0 = none): updates the plan's time and film. Not with the
    /// automatic cut (its feed already leaves a gap), never for the nozzle
    /// check, and at most [`MAX_GAP_MM`].
    pub fn set_gap(&mut self, mm: f64) {
        let mm = if self.plan.auto_cut || self.plan.nozzle_check || !self.plan.printable() {
            0.0
        } else {
            mm.clamp(0.0, MAX_GAP_MM)
        };
        let d = mm - self.plan.gap_mm;
        self.plan.film_mm += d;
        // The feed runs at ≈ 5 mm a move, well under a second each.
        self.plan.est_secs += d / 5.0 * 0.4;
        self.plan.gap_mm = mm;
    }
}

/// The longest blank-film gap a job may feed after printing, mm.
pub const MAX_GAP_MM: f64 = 50.0;

impl std::fmt::Debug for Prepared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Prepared")
            .field("plan", &self.plan)
            .finish()
    }
}

/// Apply the white shift and the weave exactly as `opendtf print-weave`
/// does (at the given white ink volume), then plan and check the job against
/// the carriage travel `max_travel` (clamped to the 13 900 ceiling). Only
/// the pass geometry is computed; buffers are encoded while printing.
pub fn weave_sheet(
    mut sheet: SheetJob,
    origin: i32,
    weave: impl Into<WeaveParams>,
    max_travel: i32,
) -> Prepared {
    let weave: WeaveParams = weave.into();
    let white_volume = weave.white;
    let limits = print_limits(max_travel);
    // The art keeps its place across the sheet: its first column fires
    // `left` columns (= counts) past the print start.
    let origin = origin + sheet.left as i32;
    let header = sheet.header;
    shift_channel_up(&header, &mut sheet.data, W, white_shift_rows(weave.mode));
    let job = Job {
        header,
        data: &sheet.data,
    };
    // Rightmost inked column: the ink width shown in the plan.
    let xmax = (0..header.rows)
        .flat_map(|y| (0..CHANNELS).map(move |c| (c, y)))
        .filter_map(|(c, y)| {
            let row = job.row(c, y);
            row.iter()
                .rposition(|&b| b != 0)
                .map(|bi| bi as u32 * 4 + 3 - row[bi].trailing_zeros() / 2)
        })
        .max()
        .unwrap_or(0);

    let geometry: Vec<(u32, Pass)> = weave::Weaver::with_volume(&job, weave)
        .geometry()
        .into_iter()
        // The printer's overrun and origin offset: the plan's carriage
        // targets and the travel check are per printer.
        .map(|(n, mut p)| {
            p.origin = origin;
            (n, p.with_model(model()))
        })
        .collect();
    let ns: Vec<u32> = geometry.iter().map(|g| g.0).collect();
    let feeds = weave::feed_steps_for(weave, &ns);
    let (mut lo, mut hi) = (i32::MAX, i32::MIN);
    for (_, p) in &geometry {
        for t in [p.pre_roll(), p.run_out()] {
            lo = lo.min(t);
            hi = hi.max(t);
        }
    }
    let largest_pass: u64 = geometry
        .iter()
        .map(|(_, p)| p.columns() as u64 * 720)
        .max()
        .unwrap_or(0);
    let mm = |px: u32, dpi: u32| px as f64 / dpi as f64 * 25.4;
    let mut plan = Plan {
        passes: geometry.len(),
        est_secs: geometry.len() as f64 * secs_per_pass_at(weave.direction, weave.speed)
            + SETUP_SECS,
        film_mm: feeds.iter().map(|&f| f as f64).sum::<f64>() / Y_STEPS_PER_MM,
        print_mm: mm(header.rows, header.dpi_y),
        ink_width_mm: mm(xmax + 1, DPI_X),
        min_target: if geometry.is_empty() { 0 } else { lo },
        max_target: if geometry.is_empty() { 0 } else { hi },
        max_travel: limits.max_target,
        buffer_bytes: sheet.data.len() as u64
            + largest_pass * opendtf_usb::one_pass::PEAK_HOST_PASSES as u64,
        blocker: None,
        warnings: Vec::new(),
        nozzle_check: false,
        align: None,
        choke_test: None,
        white_volume,
        feather: weave.step,
        direction: weave.direction,
        speed: weave.speed,
        home_adjust: weave.home_adjust,
        auto_cut: false,
        gap_mm: 0.0,
        drops: crate::cost::Drops::count(&header, &sheet.data),
        mode: weave.mode,
    };
    let limit = limits.max_target;
    // Ink past the film's edges was clipped when the sheet was composed:
    // say so, per design.
    for (name, cols) in &sheet.overruns {
        plan.warnings.push(format!(
            "{name} runs {:.2} in past the film edge; that part won't print.",
            *cols as f64 / DPI_X as f64
        ));
    }
    if geometry.is_empty() {
        plan.blocker = Some("Nothing to print: the weave produced no passes.".into());
    } else if hi > limit && sheet.left > 0 && hi - sheet.left as i32 <= limit {
        // It would fit nearer the home end: say how far to move it.
        let over = hi - limit;
        let name = sheet
            .extents
            .iter()
            .max_by_key(|e| e.2)
            .map(|e| e.0.clone())
            .filter(|n| !n.is_empty())
            .map_or("The artwork".to_string(), |n| format!("“{n}”"));
        // Measuring may allow more (the default travel is a safe guess).
        let measure = if limit < opendtf_protocol::motion::TRAVEL_CEILING {
            ", or measure your carriage travel (Settings › Printers › Calibration › Measure…)"
        } else {
            ""
        };
        crate::support::info(format!(
            "far edge: {name} needs carriage target {hi}, limit {limit}"
        ));
        plan.blocker = Some(format!(
            "Too close to the far edge for this printer: move {name} {:.2} in toward the \
             home side{measure}.",
            over as f64 / 720.0
        ));
    } else if hi > limit || lo < limits.min_target {
        // Toward-home pre-roll = X1 + origin + 574 + 850, so X1 ≤ limit − that.
        let max_mm = mm((limit - origin - 574 - 850).max(0) as u32, DPI_X);
        let calibrate = if limit < opendtf_protocol::motion::TRAVEL_CEILING {
            " (this printer's carriage travel: Settings › Printers › Calibration › Measure…)"
        } else {
            ""
        };
        plan.blocker = Some(format!(
            "Too wide to print: the artwork spans {:.0} mm across the film, which needs \
             carriage target {hi} (limit {limit}{calibrate}). At this margin about \
             {max_mm:.0} mm can print: narrow the artwork, lower the print start, or \
             measure the travel in Settings › Printers › Calibration.",
            plan.ink_width_mm,
        ));
    } else if let Some(k) = feeds
        .iter()
        .position(|&f| f != 0 && !(2..=Y_MAX_PASS_FEED_STEPS).contains(&f))
    {
        plan.blocker = Some(format!(
            "A gap of {:.0} mm with no ink between pass {} and {} needs one film feed \
             longer than the {:.1} mm allowed. Move items closer together vertically.",
            feeds[k] as f64 / Y_STEPS_PER_MM,
            k + 1,
            k + 2,
            Y_MAX_PASS_FEED_STEPS as f64 / Y_STEPS_PER_MM
        ));
    }
    let source = if plan.printable() {
        Source::Sheet {
            header,
            data: sheet.data,
            volume: weave,
            origin,
        }
    } else {
        Source::None
    };
    Prepared {
        source,
        passes: geometry,
        feeds,
        plan,
    }
}

/// Compose, shift and weave the sheet (runs on a worker: large sheets take
/// seconds and hundreds of MB).
/// The carriage travel comes from the printer profile (`printer.toml`).
pub fn prepare(
    items: &[SheetItem],
    roll_mm: f32,
    mirror: bool,
    margin_mm: f32,
    weave: impl Into<WeaveParams>,
) -> Result<Prepared, String> {
    let (profile, warning) = PrinterProfile::load();
    let mut prep = prepare_with(
        items,
        roll_mm,
        mirror,
        margin_mm,
        weave,
        profile.effective_max_travel(),
    )?;
    if let Some(w) = warning {
        prep.plan.warnings.push(w);
    }
    Ok(prep)
}

/// [`prepare`] with an explicit carriage travel.
pub fn prepare_with(
    items: &[SheetItem],
    roll_mm: f32,
    mirror: bool,
    margin_mm: f32,
    weave: impl Into<WeaveParams>,
    max_travel: i32,
) -> Result<Prepared, String> {
    let origin = opendtf_protocol::pass::margin_mm_to_origin(margin_mm as f64);
    let weave = weave.into();
    let rotate = weave.model.image_rotation() == 180;
    let mut sheet = compose_sheet_with(items, roll_mm, mirror, rotate, weave.mode)?;
    if rotate {
        rows_bottom_first(&mut sheet);
    }
    Ok(weave_sheet(sheet, origin, weave, max_travel))
}

// ── the print job ──────────────────────────────────────────────────────

/// Progress of a running job, shared between the worker and the UI.
#[derive(Debug, Clone, Default)]
pub struct Progress {
    /// Passes printed so far.
    pub done: usize,
    pub total: usize,
    /// Latest driver log line.
    pub last: String,
    /// Set once the job has ended (and the USB device is closed).
    pub finished: Option<Result<f64, String>>,
    /// Pause / cancel requests to the driver and the phase it reports.
    pub control: Arc<JobControl>,
}

/// The error text of a job the user canceled (`PassError::Canceled`).
pub const CANCELED: &str = "canceled";

impl Progress {
    pub fn percent(&self) -> u32 {
        (100 * self.done).checked_div(self.total).unwrap_or(0) as u32
    }
}

/// Only one job at a time, process-wide.
static BUSY: AtomicBool = AtomicBool::new(false);

/// A print job (or the start-up phase of one) is running.
pub fn busy() -> bool {
    BUSY.load(Ordering::SeqCst)
}

pub(crate) struct BusyGuard;
impl Drop for BusyGuard {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::SeqCst);
    }
}

/// Claim [`BUSY`] for a short printer operation off the print worker (the
/// printer service sending the white-ink timing): `None` while a job,
/// maintenance or a manual move runs. No job can start until it is dropped.
pub(crate) fn claim_busy() -> Option<BusyGuard> {
    BUSY.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .ok()
        .map(|_| BusyGuard)
}

/// The white-ink timing from the preferences, for every printer the app
/// opens ([`open_printer`], the printer service). One process-wide value
/// because the print worker opens its printer on its own thread; set by
/// `State::push_keep_alive` whenever the preferences change.
static WHITE_INK: Mutex<Option<opendtf_usb::maint::WhiteTiming>> = Mutex::new(None);

pub fn set_white_ink(t: opendtf_usb::maint::WhiteTiming) {
    if let Ok(mut w) = WHITE_INK.lock() {
        *w = Some(t.or_default());
    }
}

/// The timing in use (the Lancelot defaults until the preferences load).
pub fn white_ink() -> opendtf_usb::maint::WhiteTiming {
    WHITE_INK.lock().ok().and_then(|w| *w).unwrap_or_default()
}

/// The printer model from the preferences, for every printer the app opens
/// (`None`: not chosen yet; the app refuses printing and maintenance then).
#[cfg(not(test))]
static MODEL: Mutex<Option<opendtf_protocol::model::PrinterModel>> = Mutex::new(None);

// Tests run in parallel and each sets its own model: one per test thread,
// so a test choosing the original M1630 can't change another's print.
#[cfg(test)]
thread_local! {
    static MODEL: Mutex<Option<opendtf_protocol::model::PrinterModel>> =
        const { Mutex::new(None) };
}

fn with_model<T>(f: impl FnOnce(&Mutex<Option<opendtf_protocol::model::PrinterModel>>) -> T) -> T {
    #[cfg(not(test))]
    return f(&MODEL);
    #[cfg(test)]
    return MODEL.with(f);
}

pub fn set_model(m: Option<opendtf_protocol::model::PrinterModel>) {
    // The chosen printer's travel and feed calibration (printer.toml); a
    // pre-1.12 file's computer-wide values become this printer's. Never in
    // tests (they'd write the real file).
    #[cfg(not(test))]
    if let Some(m) = m {
        opendtf_protocol::profile::select(m.key());
        if let Some(path) = PrinterProfile::default_path() {
            match opendtf_protocol::profile::migrate_to(&path, m.key()) {
                Ok(true) => crate::support::info(format!(
                    "printer.toml: the saved travel and feed calibration are now the {}'s",
                    m.label()
                )),
                Ok(false) => {}
                Err(e) => crate::support::info(format!("printer.toml not migrated: {e}")),
            }
        }
    }
    with_model(|w| {
        if let Ok(mut w) = w.lock() {
            *w = m;
        }
    })
}

/// The model in use; the Pro if none is set (the app never drives an
/// unset printer: [`crate::State::refuse_no_model`]).
pub fn model() -> opendtf_protocol::model::PrinterModel {
    with_model(|w| w.lock().ok().and_then(|w| *w).unwrap_or_default())
}

/// "pass k/N: …" → k.
fn pass_done(line: &str) -> Option<usize> {
    let rest = line.trim_start().strip_prefix("pass ")?;
    let (k, _) = rest.split_once('/')?;
    k.parse().ok()
}

/// Add a hint to driver errors the user can act on.
/// What the user sees when the printer is still on another USB driver
/// (Windows: the Lancelot driver Colorbox uses).
pub const DRIVER_CONFLICT: &str = if cfg!(windows) {
    "The printer is still using the Lancelot driver, so OpenDTF can't control it."
} else {
    "Another driver has the printer, so OpenDTF can't control it."
};

/// A USB error saying another driver owns the device (nusb's "incompatible
/// driver is installed for this device", or a not-supported transfer).
pub fn driver_conflict(err: &str) -> bool {
    let e = err.to_ascii_lowercase();
    e.contains("incompatible driver") || (e.contains("usb:") && e.contains("not supported"))
}

pub fn explain(err: &str) -> String {
    if driver_conflict(err) {
        // The raw error stays in the support log.
        crate::support::info(format!("printer error (driver conflict): {err}"));
        DRIVER_CONFLICT.to_string()
    } else if err.contains("not idle") || err.contains("opendtf init") {
        format!(
            "{err}\nThe printer hasn't been started up. Press \"Start printer\" next to the \
             printer status (or run `opendtf init` in a terminal), then press Print again."
        )
    } else if err.contains("opendtf park") {
        format!(
            "{err}\nThe carriage isn't at home. Run `opendtf park` in a terminal, then print again."
        )
    } else if err.contains("no device") {
        format!("{err}\nThe printer isn't on USB. Check the cable and that it's switched on.")
    } else {
        err.to_string()
    }
}

/// Start printing `prep` on a worker thread. The worker opens the printer,
/// runs `print_passes` (which validates everything before moving and aborts
/// safely on any failure), and closes the device when it returns. Each driver
/// log line updates the shared [`Progress`] and wakes the UI.
///
/// The job can be paused and canceled through `Progress::control`; the
/// driver acts on it only at safe points (`opendtf_usb::control`).
pub fn start(prep: Prepared, wake: Option<rune::Waker>) -> Result<Arc<Mutex<Progress>>, String> {
    if !prep.plan.printable() {
        return Err(prep.plan.blocker.unwrap_or_default());
    }
    let total = prep.passes.len();
    spawn_job(
        "opendtf-print",
        total,
        wake,
        |p, line| {
            if let Some(k) = pass_done(line) {
                p.done = k;
                // Each pass's line (its timing) goes to the support log.
                crate::support::info(line.trim());
            }
        },
        move |log, ctl| {
            let r = run(&prep, log, ctl);
            drop(prep);
            r
        },
    )
}

/// Tests: print `prep` on the simulated printer `printer` on a worker
/// thread, exactly as [`start`] does on the real one (without claiming
/// [`BUSY`]: nothing touches USB).
#[cfg(test)]
pub fn start_on(
    prep: Prepared,
    mut printer: opendtf_usb::printer::Printer,
) -> Result<Arc<Mutex<Progress>>, String> {
    if !prep.plan.printable() {
        return Err(prep.plan.blocker.unwrap_or_default());
    }
    let total = prep.passes.len();
    spawn_worker(
        "opendtf-print-sim",
        total,
        None,
        false,
        |p, line| {
            if let Some(k) = pass_done(line) {
                p.done = k;
            }
        },
        move |log, ctl| run_on(&mut printer, &prep, log, ctl),
        None,
    )
}

/// One job on the print worker: claims [`BUSY`] (one job at a time; the
/// panel keep-alive pauses while it is set), waits for a running start-up,
/// runs `job` with a log that updates the shared [`Progress`] (through
/// `on_line`) and wakes the UI, catches panics, and releases [`BUSY`].
fn spawn_job(
    name: &str,
    total: usize,
    wake: Option<rune::Waker>,
    on_line: impl Fn(&mut Progress, &str) + Send + 'static,
    job: impl FnOnce(&mut dyn FnMut(&str), &JobControl) -> Result<(), String> + Send + 'static,
) -> Result<Arc<Mutex<Progress>>, String> {
    spawn_worker(name, total, wake, true, on_line, job, Some(recover_usb()))
}

/// After a panic on the worker: bring the head home and cap it (opens the
/// printer again: the job's connection went with the panic).
type Recover = Box<dyn FnOnce(&mut dyn FnMut(&str)) -> Result<(), String> + Send>;

/// The real printer's [`Recover`].
fn recover_usb() -> Recover {
    Box::new(|log| {
        let mut printer = open_printer()?;
        crate::safety::recover_on(&mut printer, log).map(|_| ())
    })
}

/// [`spawn_job`], optionally without claiming [`BUSY`] (the simulated
/// printer in tests, which never touches USB).
fn spawn_worker(
    name: &str,
    total: usize,
    wake: Option<rune::Waker>,
    claim_busy: bool,
    on_line: impl Fn(&mut Progress, &str) + Send + 'static,
    job: impl FnOnce(&mut dyn FnMut(&str), &JobControl) -> Result<(), String> + Send + 'static,
    recover: Option<Recover>,
) -> Result<Arc<Mutex<Progress>>, String> {
    // SeqCst pairs with `device::begin_startup`: a start-up never begins
    // once this flag is set, and the worker below waits for one in progress.
    if claim_busy
        && BUSY
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
    {
        return Err("A print job is already running.".into());
    }
    let control = Arc::new(JobControl::new());
    crate::safety::register(&control);
    let progress = Arc::new(Mutex::new(Progress {
        total,
        last: "Opening the printer…".into(),
        control: control.clone(),
        ..Default::default()
    }));
    let shared = progress.clone();
    let spawned = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let _busy = claim_busy.then_some(BusyGuard);
            let wake = || {
                if let Some(w) = &wake {
                    w()
                }
            };
            let mut log = |line: &str| {
                if let Ok(mut p) = shared.lock() {
                    on_line(&mut p, line);
                    p.last = line.trim().to_string();
                }
                wake();
            };
            // Never run while the printer is starting up: wait for it.
            if crate::device::starting() {
                log("waiting for the printer to finish starting up");
                while crate::device::starting() {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
            let t = Instant::now();
            // A panic in the job drops its printer (pump off) on the way
            // out; the carriage is then brought home and capped, on a new
            // connection, before the job counts as ended.
            let result =
                crate::safety::catching(|| job(&mut log, &control)).unwrap_or_else(|msg| {
                    log(&format!(
                        "print worker crashed: {msg}; returning home and capping"
                    ));
                    let recovered = match recover {
                        Some(r) => crate::safety::catching(|| r(&mut log))
                            .unwrap_or_else(|m| Err(format!("the recovery crashed too: {m}"))),
                        None => Err("no printer to recover".into()),
                    };
                    Err(crate::safety::crash_report(&msg, recovered))
                });
            control.set_phase(Phase::Ended);
            crate::safety::lock(&shared).finished =
                Some(result.map(|()| t.elapsed().as_secs_f64()));
            wake();
        });
    if let Err(e) = spawned {
        if claim_busy {
            BUSY.store(false, Ordering::SeqCst);
        }
        return Err(format!("Couldn't start the print worker: {e}"));
    }
    Ok(progress)
}

// ── maintenance ────────────────────────────────────────────────────────

/// A maintenance operation run on the print worker (the nozzle check is a
/// print job and goes through [`start`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaintOp {
    Clean,
    /// Power ink flushing (CAPTURE013): a 5 s capped pump and an 8.3 s
    /// soak, then the head clean.
    PowerFlush,
    LoadInk,
    /// "Cut film now": the automatic cutter's sequence on request.
    Cut,
}

impl MaintOp {
    pub fn title(self) -> &'static str {
        match self {
            MaintOp::Clean => "Head cleaning",
            MaintOp::PowerFlush => "Power flush",
            MaintOp::LoadInk => "Load ink",
            MaintOp::Cut => "Cut film now",
        }
    }
    /// One line for the maintenance menu.
    pub fn summary(self) -> &'static str {
        match self {
            MaintOp::Clean => "Suction, wipe and head flush; ends capped",
            MaintOp::PowerFlush => "A strong flush for clogged nozzles, then a head cleaning",
            MaintOp::LoadInk => "Draws ink into the head through the cap",
            MaintOp::Cut => "Feeds 100 mm, cuts across the film, pulls back 60 mm",
        }
    }
    pub fn duration(self) -> &'static str {
        match self {
            MaintOp::Clean => "≈ 40 s",
            MaintOp::PowerFlush => "≈ 50 s",
            MaintOp::LoadInk => "≈ 6 s",
            MaintOp::Cut => "≈ 25 s",
        }
    }
    /// Status-bar verb while it runs.
    pub fn running(self) -> &'static str {
        match self {
            MaintOp::Clean => "Cleaning",
            MaintOp::PowerFlush => "Power flushing",
            MaintOp::LoadInk => "Loading ink",
            MaintOp::Cut => "Cutting the film",
        }
    }
    /// What happens, for the confirmation dialog.
    pub fn steps(self) -> &'static [(&'static str, &'static str)] {
        match self {
            MaintOp::Clean => &[
                (
                    "1 · Capped pulse",
                    "0.3 s of suction through the cap, then a 4 s soak",
                ),
                (
                    "2 · Wipe",
                    "Cap lowers; the carriage moves ≈ 55 mm out, sweeps ≈ 65 mm across the raised wiper, then returns home",
                ),
                ("3 · Drain", "4 s of pump with the cap open"),
                (
                    "4 · Flush",
                    "Cap rises part-way, 8 s of pump while the head is held still (no firing)",
                ),
                (
                    "5 · Drain, cap",
                    "Cap lowers, 6 s of pump, then the head is capped",
                ),
            ],
            MaintOp::PowerFlush => &[
                (
                    "1 · Strong suction",
                    "5 s of pump through the sealed cap, then an 8 s soak",
                ),
                (
                    "2 · Head cleaning",
                    "The normal head cleaning: capped pulse, wipe, drains and flush, then capped",
                ),
            ],
            MaintOp::LoadInk => &[
                (
                    "1 · Cap",
                    "The head stays capped (it is capped first if it isn't)",
                ),
                (
                    "2 · Suction",
                    "5 s of pump through the sealed cap draws ink into the head",
                ),
                ("3 · Done", "Pump off; nothing else moves"),
            ],
            MaintOp::Cut => &[
                ("1 · Feed", "Cap lowers; the film moves 100 mm forward"),
                (
                    "2 · Cut",
                    "The cutter goes on and the carriage crosses the film once, away from home (≈ 5 s, stops before 12 000 counts)",
                ),
                (
                    "3 · Return",
                    "Cutter off first, then the carriage returns home and parks",
                ),
                (
                    "4 · Pull back",
                    "The film moves 60 mm back (never more than it was fed), then the head is capped",
                ),
            ],
        }
    }
    /// Ink drawn into the waste tank, as a hint.
    pub fn pump_note(self) -> &'static str {
        match self {
            MaintOp::Clean => "Pump time 18.3 s (limit 20 s); the waste tank fills a little",
            MaintOp::PowerFlush => {
                "Pump time 23.3 s (limit 24 s): much more ink than a head cleaning"
            }
            MaintOp::LoadInk => "Pump time 5 s (limit 20 s)",
            MaintOp::Cut => "No pump; the cutter is on for ≈ 5 s (limit 8 s)",
        }
    }
}

/// Run `op` on the print worker; progress is the operation's percentage
/// (`Progress::done` in tenths of a percent, `total` = 1000).
pub fn start_maint(op: MaintOp, wake: Option<rune::Waker>) -> Result<Arc<Mutex<Progress>>, String> {
    spawn_job(
        "opendtf-maint",
        1000,
        wake,
        |p, line| {
            if let Some(pct) = opendtf_usb::maint::progress_percent(line) {
                p.done = (pct * 10.0).round() as usize;
            }
        },
        move |log, _| {
            // Every step line goes to the file log too, off the printer's
            // thread (the moves keep their timing): the support bundle shows
            // each step.
            let (tx, rx) = std::sync::mpsc::channel::<String>();
            let writer = std::thread::spawn(move || {
                for l in rx {
                    crate::support::info(format!("maint: {l}"));
                }
            });
            let mut flog = |l: &str| {
                let _ = tx.send(l.to_string());
                log(l)
            };
            flog("opening the printer");
            let r = (|| {
                let mut printer = open_printer()?;
                let r = match op {
                    MaintOp::Clean => printer.clean(&mut flog).map_err(|e| e.to_string()),
                    MaintOp::PowerFlush => {
                        printer.power_flush(&mut flog).map_err(|e| e.to_string())
                    }
                    MaintOp::LoadInk => printer.load_ink(&mut flog).map_err(|e| e.to_string()),
                    MaintOp::Cut => printer
                        .cut(&mut flog, &JobControl::new())
                        .map(|_| ())
                        .map_err(|e| e.to_string()),
                };
                drop(printer);
                r
            })();
            drop(flog);
            drop(tx);
            let _ = writer.join();
            r
        },
    )
}

// ── jog, feed, home & cap ─────────────────────────────────────────────

/// A manual printer action from the toolbar arrows / Printer menu, run on
/// the print worker like a job (one at a time, never during a print,
/// maintenance or start-up). The device is opened for the action and closed
/// after it, like the panel keep-alive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ManualOp {
    /// Carriage by this many mm: positive = away from home.
    Jog(f64),
    /// Film forward by this many mm.
    Feed(f64),
    /// Film back by this many mm (front-panel UP): from home only. No
    /// cumulative limit: the film goes back as freely as forward (as in
    /// Colorbox).
    FeedBack(f64),
    HomeAndCap,
    /// The Film Cutting Switch: cut where the film is, no feeds
    /// (`Printer::cut_manual`, CAPTURE010 §4).
    ManualCut,
    /// A printer-menu arrow held down: keeps moving until released
    /// ([`start_hold`]; never run through [`run_manual`]).
    Hold(HoldMove),
    /// A front-panel arrow held down: one move until the key is released
    /// (the worker reads the key itself, CAPTURE014).
    PanelHold(HoldMove),
    /// Settings › Calibration › Measure…: walk the carriage out in checked
    /// steps to the end of its travel, then home and cap
    /// ([`opendtf_usb::travel::run_travel_test`]); the outcome waits in
    /// [`take_travel_result`].
    MeasureTravel,
}

/// The in-app travel measurement starts its walk here: well inside any
/// printer's travel (the original M1630 ends near 12 030), unlike the
/// CLI's 13 000 approach, which suits only the M1630 Pro.
pub const TRAVEL_MEASURE_FROM: i32 = 10_000;
/// Its step: 100 counts (3.5 mm) up to [`TRAVEL_MEASURE_FINE_FROM`], then
/// [`TRAVEL_MEASURE_FINE`] (1 mm), so a printer whose travel ends early
/// meets its end at most 1 mm into a slow move.
pub const TRAVEL_MEASURE_STEP: i32 = 100;
/// Where the fine steps begin (the original M1630 ends near 12 030).
pub const TRAVEL_MEASURE_FINE_FROM: i32 = 11_500;
/// The fine step: 30 counts, 1 mm.
pub const TRAVEL_MEASURE_FINE: i32 = 30;

static TRAVEL_RESULT: std::sync::Mutex<Option<opendtf_usb::travel::TravelOutcome>> =
    std::sync::Mutex::new(None);

/// The last travel measurement's outcome (once).
pub fn take_travel_result() -> Option<opendtf_usb::travel::TravelOutcome> {
    TRAVEL_RESULT.lock().ok()?.take()
}

/// The printer, with Stop checked before every step of the walk.
struct StoppableTravel<'a> {
    p: &'a mut opendtf_usb::printer::Printer,
    ctl: &'a JobControl,
}

impl opendtf_usb::travel::TravelIo for StoppableTravel<'_> {
    fn position(&mut self) -> Result<i32, String> {
        opendtf_usb::travel::TravelIo::position(self.p)
    }
    fn status(&mut self) -> Result<u8, String> {
        opendtf_usb::travel::TravelIo::status(self.p)
    }
    fn move_to(&mut self, to: i32) -> Result<i32, String> {
        if self.ctl.cancel_requested() {
            return Err("stopped".into());
        }
        opendtf_usb::travel::TravelIo::move_to(self.p, to)
    }
    fn home_and_cap(&mut self, log: &mut dyn FnMut(&str)) -> Result<(), String> {
        opendtf_usb::travel::TravelIo::home_and_cap(self.p, log)
    }
}

/// Run the travel walk on any carriage (the printer, or the simulator in
/// tests) and keep the outcome for the app.
pub fn measure_travel(
    io: &mut dyn opendtf_usb::travel::TravelIo,
    log: &mut dyn FnMut(&str),
) -> Result<(), String> {
    let out = opendtf_usb::travel::run_travel_walk(
        io,
        TRAVEL_MEASURE_FROM,
        TRAVEL_MEASURE_FINE_FROM,
        TRAVEL_MEASURE_STEP,
        TRAVEL_MEASURE_FINE,
        opendtf_usb::travel::TRAVEL_TEST_MAX,
        log,
    )?;
    let returned = out.returned.clone();
    if let Ok(mut r) = TRAVEL_RESULT.lock() {
        *r = Some(out);
    }
    returned
}

/// What a held printer-menu arrow moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldMove {
    CarriageAway,
    CarriageHome,
    FilmForward,
    /// Film back (front-panel UP; from home).
    FilmBack,
}

impl HoldMove {
    /// A film hold (not the carriage).
    pub fn film(self) -> bool {
        matches!(self, HoldMove::FilmForward | HoldMove::FilmBack)
    }

    /// For the log: "film forward".
    pub fn label(self) -> &'static str {
        match self {
            HoldMove::CarriageAway => "carriage away",
            HoldMove::CarriageHome => "carriage home",
            HoldMove::FilmForward => "film forward",
            HoldMove::FilmBack => "film back",
        }
    }

    pub fn running(self) -> &'static str {
        match self {
            HoldMove::CarriageAway => "Moving the carriage away from home (release to stop)",
            HoldMove::CarriageHome => "Moving the carriage toward home (release to stop)",
            HoldMove::FilmForward => "Feeding the film (release to stop)",
            HoldMove::FilmBack => "Pulling the film back (release to stop)",
        }
    }
    pub fn carriage(self) -> bool {
        matches!(self, HoldMove::CarriageAway | HoldMove::CarriageHome)
    }
}

/// The worker stops a hold when the app's heartbeat is older than this: a
/// stalled or lost UI can't keep the carriage moving.
pub const HOLD_DEADMAN: std::time::Duration = std::time::Duration::from_millis(300);
/// How long an arrow must be held before it keeps moving; a shorter press
/// is a click (one step).
pub const HOLD_DELAY: std::time::Duration = std::time::Duration::from_millis(250);

/// The app's side of a hold: released, plus a heartbeat the UI refreshes
/// while the arrow is still down (the deadman).
#[derive(Debug)]
pub struct HoldSignal {
    released: AtomicBool,
    beat: Mutex<Instant>,
}

impl Default for HoldSignal {
    fn default() -> Self {
        Self {
            released: AtomicBool::new(false),
            beat: Mutex::new(Instant::now()),
        }
    }
}

impl HoldSignal {
    /// The arrow is still held.
    pub fn beat(&self) {
        if let Ok(mut b) = self.beat.lock() {
            *b = Instant::now();
        }
    }
    /// Released (or canceled): stop after the move in flight.
    pub fn release(&self) {
        self.released.store(true, Ordering::SeqCst);
    }
    pub fn released(&self) -> bool {
        self.released.load(Ordering::SeqCst)
    }
    /// Test helper: make the heartbeat `d` old.
    #[cfg(test)]
    pub fn age(&self, d: std::time::Duration) {
        if let Ok(mut b) = self.beat.lock() {
            *b = Instant::now() - d;
        }
    }
    /// Keep moving: not released and the heartbeat is fresh.
    pub fn keep(&self) -> bool {
        !self.released() && self.beat.lock().is_ok_and(|b| b.elapsed() < HOLD_DEADMAN)
    }
}

impl ManualOp {
    /// Status-bar verb while it runs.
    pub fn running(self) -> String {
        match self {
            ManualOp::Jog(mm) if mm < 0.0 => format!("Carriage {:.0} mm toward home", -mm),
            ManualOp::Jog(mm) => format!("Carriage {mm:.0} mm away from home"),
            ManualOp::Feed(mm) => format!("Feeding film {mm:.0} mm"),
            ManualOp::FeedBack(mm) => format!("Film back {mm:.0} mm"),
            ManualOp::HomeAndCap => "Carriage home, capping".into(),
            ManualOp::ManualCut => "Cutting the film (manual cutter)".into(),
            ManualOp::Hold(m) | ManualOp::PanelHold(m) => m.running().into(),
            ManualOp::MeasureTravel => "Measuring carriage travel".into(),
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            ManualOp::Hold(m) | ManualOp::PanelHold(m) if m.carriage() => "Carriage move",
            ManualOp::Jog(_) => "Carriage move",
            ManualOp::Hold(_) | ManualOp::PanelHold(_) => "Film feed",
            ManualOp::Feed(_) | ManualOp::FeedBack(_) => "Film feed",
            ManualOp::HomeAndCap => "Home & cap",
            ManualOp::ManualCut => "Manual cut",
            ManualOp::MeasureTravel => "Carriage travel",
        }
    }
}

/// Run a manual action on an open printer (the real one on the print
/// worker, the simulator in tests). Every action is the driver's checked
/// path: `jog` (clamped to the profile's travel), `feed_film`,
/// `feed_media(Reverse)` (from home), `home_and_cap`, `cut_manual`.
pub fn run_manual(
    printer: &mut opendtf_usb::printer::Printer,
    op: ManualOp,
    log: &mut dyn FnMut(&str),
    ctl: &JobControl,
) -> Result<(), String> {
    match op {
        ManualOp::Jog(mm) => printer
            .jog(opendtf_usb::jog::mm_to_counts(mm), log)
            .map(|at| log(&format!("carriage at {at} (head uncapped)"))),
        ManualOp::Feed(mm) => printer.feed_film(mm, log).map(|_| ()),
        ManualOp::FeedBack(mm) => printer
            .feed_media(mm, opendtf_protocol::motion::FeedDirection::Reverse, log)
            .map(|_| ()),
        ManualOp::HomeAndCap => printer.home_and_cap(log).map(|_| ()),
        ManualOp::Hold(_) => {
            return Err("a held move runs only while its arrow is held".into());
        }
        ManualOp::PanelHold(m) => {
            use opendtf_usb::keys::KeyState;
            // Held = the key register still reports a key after each
            // acknowledge (the board latches the key until acknowledged and
            // latches it again while it stays down); anything else, the
            // idle 0x60 or any other value, is the release: stop at once.
            // The last key register value read (for the log line).
            let last = std::cell::Cell::new(None::<u8>);
            let mut keep = |p: &mut opendtf_usb::printer::Printer| {
                if ctl.cancel_requested() {
                    return false;
                }
                match p.poll_key_state() {
                    Ok(KeyState::Pressed(k)) => {
                        last.set(Some(k.code()));
                        if opendtf_usb::jog::HOLD_TRACE {
                            crate::support::info(format!("trace key 400d={:02x} (held)", k.code()));
                        }
                        true
                    }
                    // Anything but a key code is a release (stop now).
                    Ok(KeyState::Other(v)) => {
                        last.set(Some(v));
                        crate::support::info(format!("trace key 400d={v:02x} (release)"));
                        false
                    }
                    Ok(KeyState::Idle) => {
                        last.set(Some(opendtf_usb::keys::KEY_IDLE));
                        crate::support::info("trace key 400d=60 (release)");
                        false
                    }
                    Err(e) => {
                        crate::support::warn(format!("trace key read failed ({e}): release"));
                        false
                    }
                }
            };
            // During the auto-cap wait only a FRESH press counts as "another
            // move asked for": the arrow still held after the carriage
            // stopped at home (or its last report) is the same press.
            let mut seen_idle = false;
            let mut interrupt = |p: &mut opendtf_usb::printer::Printer| {
                if ctl.cancel_requested() {
                    return true;
                }
                match p.poll_key_state() {
                    Ok(KeyState::Idle) => {
                        seen_idle = true;
                        false
                    }
                    Ok(KeyState::Pressed(_)) => seen_idle,
                    Ok(KeyState::Other(_)) => false,
                    Err(_) => true,
                }
            };
            crate::support::info(format!("panel hold: {} started", m.label()));
            let r = hold_with(printer, m, None, &mut keep, &mut interrupt, log);
            let reg = last
                .get()
                .map_or_else(|| "not read".to_string(), |v| format!("{v:#04x}"));
            crate::support::info(format!(
                "panel hold: {} ended ({}; key register {reg})",
                m.label(),
                match (&r, last.get()) {
                    (Err(e), _) => format!("error: {e}"),
                    _ if ctl.cancel_requested() => "canceled".into(),
                    (Ok(()), Some(opendtf_usb::keys::KEY_IDLE)) => "released".into(),
                    (Ok(()), Some(v)) if opendtf_usb::keys::is_key_code(v) => {
                        "at the end of its travel".into()
                    }
                    (Ok(()), _) => "released (the key register read neither a key nor idle)".into(),
                }
            ));
            return r;
        }
        ManualOp::MeasureTravel => {
            return measure_travel(&mut StoppableTravel { p: printer, ctl }, log);
        }
        ManualOp::ManualCut => printer.cut_manual(log, ctl).map(|r| {
            log(&format!(
                "manual cut done: cutter on {:.1} s, film not moved",
                r.cutter_ms as f64 / 1000.0
            ))
        }),
    }
    .map_err(|e| e.to_string())
}

/// Run a hold on an open printer (the real one on the print worker, the
/// simulator in tests): **one** bounded move while `signal` says the arrow is
/// still held (released, a stale heartbeat or a cancel stop it). An
/// on-screen carriage hold is capped at
/// [`opendtf_usb::jog::HOLD_X_MAX_MM`] per hold.
pub fn run_hold(
    printer: &mut opendtf_usb::printer::Printer,
    m: HoldMove,
    signal: &HoldSignal,
    log: &mut dyn FnMut(&str),
    ctl: &JobControl,
) -> Result<(), String> {
    let mut keep = |_: &mut opendtf_usb::printer::Printer| signal.keep() && !ctl.cancel_requested();
    let mut interrupt = |_: &mut opendtf_usb::printer::Printer| ctl.cancel_requested();
    crate::support::info(format!("screen hold: {} started", m.label()));
    let r = hold_with(
        printer,
        m,
        Some(opendtf_usb::jog::HOLD_X_MAX_MM),
        &mut keep,
        &mut interrupt,
        log,
    );
    crate::support::info(format!(
        "screen hold: {} ended ({})",
        m.label(),
        match &r {
            Err(e) => format!("error: {e}"),
            Ok(()) if signal.released() => "released".into(),
            Ok(()) if ctl.cancel_requested() => "canceled".into(),
            Ok(()) if !signal.keep() => "the window stopped answering".into(),
            Ok(()) => "at the end of its travel".into(),
        }
    ));
    r
}

/// The shared hold: carriage or film, the reverse budget, and the auto-cap
/// after a home-ward carriage hold that reached the travel limit (the
/// vendor caps 1.5 s after arriving home), unless `interrupt` says another
/// move is wanted first.
fn hold_with(
    printer: &mut opendtf_usb::printer::Printer,
    m: HoldMove,
    cap_mm: Option<f64>,
    keep: &mut dyn FnMut(&mut opendtf_usb::printer::Printer) -> bool,
    interrupt: &mut dyn FnMut(&mut opendtf_usb::printer::Printer) -> bool,
    log: &mut dyn FnMut(&str),
) -> Result<(), String> {
    use opendtf_usb::jog::{HOLD_AUTOCAP_AFTER, HOLD_FEED_MAX_MM, HoldEnd};
    /// Counts past the home-ward limit that still count as "at home" for the
    /// auto-cap (≈ 3.5 mm): letting go as the carriage arrives.
    const HOLD_HOME_ZONE: i32 = 100;
    match m {
        HoldMove::CarriageAway | HoldMove::CarriageHome => {
            let away = m == HoldMove::CarriageAway;
            let (end, at) = printer
                .jog_hold(away, cap_mm, keep, log)
                .map_err(|e| e.to_string())?;
            if end == HoldEnd::Limit {
                log(&format!("carriage at {at}: the travel limit"));
            }
            // Home-ward and ended at (or right next to) home, however the
            // hold ended (letting go on arrival counts as a release): park
            // and cap like the vendor driver, so the head never sits uncapped
            // at home and a film-back hold (home only) works right after.
            let home_zone = printer.limits().min_target + HOLD_HOME_ZONE;
            if !away && (end == HoldEnd::Limit || at <= home_zone) {
                printer
                    .cap_after_hold(HOLD_AUTOCAP_AFTER, interrupt, log)
                    .map_err(|e| e.to_string())?;
            }
            Ok(())
        }
        HoldMove::FilmForward | HoldMove::FilmBack => {
            // As long as the arrow is held: bounded segments, one after the
            // other (a lost connection or a crash stops within one), each
            // stopped as soon as the hold ends; no total.
            let back = m == HoldMove::FilmBack;
            let t0 = printer.now();
            let mut warned = false;
            let mut total = 0.0;
            loop {
                let (end, mm) = printer
                    .feed_hold(back, HOLD_FEED_MAX_MM, keep, log)
                    .map_err(|e| e.to_string())?;
                total += mm;
                if end != HoldEnd::Cap || !keep(printer) {
                    break;
                }
                if !warned && printer.now() - t0 >= HOLD_LONG_WARN {
                    warned = true;
                    crate::support::info(format!(
                        "film {}: still held after {} s ({total:.0} mm): feeding on",
                        if back { "back" } else { "forward" },
                        HOLD_LONG_WARN.as_secs()
                    ));
                }
            }
            if total > HOLD_FEED_MAX_MM {
                log(&format!(
                    "Film {} {total:.0} mm.",
                    if back { "back" } else { "forward" }
                ));
            }
            Ok(())
        }
    }
}

/// Fluid film holds: one smooth feed program (bounded at 1 000 mm, then the
/// next) that runs until the key or arrow is let go, as the vendor does.
/// Off, a held panel ↓/↑ repeats the bounded step (each ends by itself)
/// and the on-screen film arrow is click-only.
pub const FLUID_FILM_HOLDS: bool = true;

/// A film hold still held this long is logged (it keeps feeding: the key
/// or the arrow decides).
const HOLD_LONG_WARN: std::time::Duration = std::time::Duration::from_secs(120);

/// Start a hold on the print worker (claims the same busy flag as a job).
pub fn start_hold(
    m: HoldMove,
    signal: Arc<HoldSignal>,
    wake: Option<rune::Waker>,
) -> Result<Arc<Mutex<Progress>>, String> {
    spawn_job(
        "opendtf-hold",
        1,
        wake,
        |_, _| {},
        move |log, ctl| {
            let mut printer = open_printer()?;
            if let Some(w) = &printer.profile_warning {
                log(&format!("WARNING: {w}"));
            }
            let mut flog = |l: &str| {
                crate::support::info(format!("hold: {l}"));
                log(l)
            };
            let r = run_hold(&mut printer, m, &signal, &mut flog, ctl);
            drop(printer);
            r
        },
    )
}

/// Open the printer for the print worker. The printer service thread may
/// hold the device for the panel keys while the printer is idle; it lets go
/// within a poll (≈ 40 ms) of the busy flag being set, so a busy device is
/// retried for up to 2 s. A printer that is not on USB fails at once.
pub fn open_printer() -> Result<opendtf_usb::printer::Printer, String> {
    use opendtf_usb::UsbError;
    use opendtf_usb::printer::{Printer, PrinterError};
    let t = Instant::now();
    loop {
        match Printer::open() {
            Ok(mut p) => {
                // Restores after a clean, a job or a cut use the user's
                // circulation timing.
                p.set_white_ink(white_ink());
                p.set_model(model());
                return Ok(p);
            }
            Err(e @ PrinterError::Usb(UsbError::NotFound(..))) => return Err(e.to_string()),
            Err(e) if t.elapsed() >= std::time::Duration::from_secs(2) => {
                return Err(e.to_string());
            }
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(50)),
        }
    }
}

/// Run `op` on the print worker (claims the same busy flag as a job).
pub fn start_manual(
    op: ManualOp,
    wake: Option<rune::Waker>,
) -> Result<Arc<Mutex<Progress>>, String> {
    spawn_job(
        "opendtf-manual",
        1,
        wake,
        |_, _| {},
        move |log, ctl| {
            let mut printer = open_printer()?;
            if let Some(w) = &printer.profile_warning {
                log(&format!("WARNING: {w}"));
            }
            // Every line of a manual move goes to the file log too (film
            // stops and their checks included).
            let mut flog = |l: &str| {
                crate::support::info(format!("manual: {l}"));
                log(l)
            };
            let r = run_manual(&mut printer, op, &mut flog, ctl);
            drop(printer);
            r
        },
    )
}

/// Open the printer, print, close it (the `Printer` drops at the end).
///
/// A sheet is streamed: the weave encodes each pass on a helper thread a
/// couple of passes ahead ([`opendtf_usb::one_pass::prefetch`]) and the
/// driver checks every pass against the geometry it validated before the
/// job started. The printer applies its own calibrated limits (loaded when
/// it opens), so a profile changed since planning can only refuse, never
/// widen, what this plan allowed.
fn run(prep: &Prepared, log: &mut dyn FnMut(&str), ctl: &JobControl) -> Result<(), String> {
    if matches!(prep.source, Source::None) {
        return Err(prep.plan.blocker.clone().unwrap_or_default());
    }
    log("opening the printer");
    let mut printer = open_printer()?;
    if let Some(w) = &printer.profile_warning {
        log(&format!("WARNING: {w}"));
    }
    let r = run_on(&mut printer, prep, log, ctl);
    drop(printer);
    r
}

/// Print `prep` on an open printer (the real one from [`run`], the
/// simulator in tests), then the automatic cut or the gap feed.
fn run_on(
    printer: &mut opendtf_usb::printer::Printer,
    prep: &Prepared,
    log: &mut dyn FnMut(&str),
    ctl: &JobControl,
) -> Result<(), String> {
    if matches!(prep.source, Source::None) {
        return Err(prep.plan.blocker.clone().unwrap_or_default());
    }
    let geometry: Vec<Pass> = prep.passes.iter().map(|g| g.1).collect();
    (match &prep.source {
        Source::Ready { bufs } => {
            let passes: Vec<(Pass, &[u8])> = geometry
                .iter()
                .copied()
                .zip(bufs.iter().map(Vec::as_slice))
                .collect();
            printer.print_passes_ctl(&passes, &prep.feeds, log, ctl)
        }
        Source::Sheet {
            header,
            data,
            volume,
            origin,
        } => {
            let job = Job {
                header: *header,
                data,
            };
            let expected = &prep.passes;
            let origin = *origin;
            // Yields (pass, buffer) in plan order; a pass number that differs
            // from the plan ends the stream, which the driver treats as an
            // error (abort) after the passes already printed.
            let mut i = 0;
            let stream = weave::Weaver::with_volume(&job, *volume).map_while(move |mut p| {
                let ok = expected.get(i).is_some_and(|e| e.0 == p.n);
                i += 1;
                p.pass.origin = origin;
                ok.then_some((p.pass, p.buf))
            });
            let direction = prep.plan.direction;
            opendtf_usb::one_pass::prefetch(stream, opendtf_usb::one_pass::PREFETCH_DEPTH, |next| {
                printer.print_stream_dir(&geometry, &prep.feeds, next, log, ctl, direction)
            })
        }
        Source::None => unreachable!("checked above"),
    })
    // Automatic cutter: only after a job that printed completely (never
    // after an error or a cancel), on the same connection, still BUSY.
    .and_then(|()| {
        if prep.plan.auto_cut {
            log("automatic cutter: feed 100 mm, cut, pull back 60 mm");
            printer.cut(log, ctl).map(|r| {
                log(&format!(
                    "cut done: fed {:.0} mm, pulled back {:.0} mm",
                    r.fed_steps as f64 / Y_STEPS_PER_MM,
                    r.retracted_steps as f64 / Y_STEPS_PER_MM
                ))
            })
        } else if prep.plan.gap_mm > 0.0 {
            // The job queue's gap between jobs: blank film, same rule.
            log(&format!(
                "gap before the next job: feed {:.0} mm",
                prep.plan.gap_mm
            ));
            printer.feed_film(prep.plan.gap_mm, log).map(|_| ())
        } else {
            Ok(())
        }
    })
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hold_keeps_going_only_while_released_is_unset_and_the_heartbeat_is_fresh() {
        let s = HoldSignal::default();
        assert!(s.keep());
        s.age(HOLD_DEADMAN + std::time::Duration::from_millis(50));
        assert!(!s.keep(), "a stale heartbeat stops it (lost UI)");
        s.beat();
        assert!(s.keep());
        s.release();
        assert!(!s.keep() && s.released());
        s.beat();
        assert!(!s.keep(), "a release is final");
    }

    /// A film hold held for `ms` of the simulator's time (the on-screen
    /// heartbeat runs on the wall clock, too fast a test would never see).
    fn film_hold_for(
        p: &mut opendtf_usb::printer::Printer,
        back: bool,
        ms: u64,
        log: &mut dyn FnMut(&str),
    ) {
        let until = p.now() + std::time::Duration::from_millis(ms);
        let m = if back {
            HoldMove::FilmBack
        } else {
            HoldMove::FilmForward
        };
        hold_with(
            p,
            m,
            None,
            &mut |p: &mut opendtf_usb::printer::Printer| p.now() < until,
            &mut |_: &mut opendtf_usb::printer::Printer| false,
            log,
        )
        .unwrap();
    }

    #[test]
    fn a_home_ward_hold_to_the_limit_caps_and_film_back_runs_freely() {
        use opendtf_usb::sim_wire::sim_printer;
        let ctl = JobControl::new();
        let mut log = |_: &str| {};
        let (mut p, sim) = sim_printer(13_000);
        run_manual(&mut p, ManualOp::Jog(60.0), &mut log, &ctl).unwrap();
        assert!(!sim.lock().unwrap().capped_now());
        // Held home within one segment: reaches the limit, then caps.
        run_hold(
            &mut p,
            HoldMove::CarriageHome,
            &HoldSignal::default(),
            &mut log,
            &ctl,
        )
        .unwrap();
        assert!(sim.lock().unwrap().capped_now(), "auto-capped");
        // Film back right after (parked at home): no cumulative budget, as
        // in Colorbox. Held 45 s: one 1 000 mm program, then the next, for
        // as long as it's held.
        let mut lines = Vec::new();
        film_hold_for(&mut p, true, 45_000, &mut |l| lines.push(l.to_string()));
        assert!(
            lines.last().is_some_and(|l| l.starts_with("Film back ")),
            "{lines:?}"
        );
        {
            let s = sim.lock().unwrap();
            assert!(s.reverse_feeds.len() >= 2, "{:?}", s.reverse_feeds);
            assert!(
                s.reverse_feeds
                    .iter()
                    .all(|&st| st <= opendtf_protocol::motion::HOLD_MAX_STEPS),
                "{:?}",
                s.reverse_feeds
            );
            assert_eq!(s.feed_stops, 1, "stopped once, at the release");
        }
        // Forward still works the same.
        film_hold_for(&mut p, false, 2_000, &mut log);
        let s = sim.lock().unwrap();
        assert!(s.violations.is_empty(), "{:?}", s.violations);
        assert!(s.pump_runs.is_empty());
    }

    #[test]
    fn held_moves_run_on_the_simulator_and_stop_when_told() {
        use opendtf_usb::sim_wire::sim_printer;
        let ctl = JobControl::new();
        let mut log = |_: &str| {};
        // Held away: one move, capped per on-screen hold, no rule broken.
        let (mut p, sim) = sim_printer(13_000);
        let held = HoldSignal::default();
        run_hold(&mut p, HoldMove::CarriageAway, &held, &mut log, &ctl).unwrap();
        let far = sim.lock().unwrap().x;
        let cap = opendtf_usb::jog::mm_to_counts(opendtf_usb::jog::HOLD_X_MAX_MM) as f64;
        assert!((far - (2.0 + cap)).abs() <= 15.0, "{far}");
        // Released, a stale heartbeat or a cancel: nothing more moves.
        let released = HoldSignal::default();
        released.release();
        run_hold(&mut p, HoldMove::CarriageHome, &released, &mut log, &ctl).unwrap();
        let stale = HoldSignal::default();
        stale.age(HOLD_DEADMAN * 2);
        run_hold(&mut p, HoldMove::CarriageHome, &stale, &mut log, &ctl).unwrap();
        let canceled = JobControl::new();
        canceled.cancel();
        run_hold(
            &mut p,
            HoldMove::CarriageHome,
            &HoldSignal::default(),
            &mut log,
            &canceled,
        )
        .unwrap();
        assert_eq!(sim.lock().unwrap().x, far);
        // Film: held forward for 5 s (two segments and a stop).
        film_hold_for(&mut p, false, 5_000, &mut log);
        let s = sim.lock().unwrap();
        assert!(s.violations.is_empty(), "{:?}", s.violations);
        assert!(s.pump_runs.is_empty(), "the pump never runs");
        assert!(
            !s.writes
                .iter()
                .any(|w| (0x40D0..=0x40DF).contains(&w.addr) || (0x5000..=0x5FFF).contains(&w.addr)),
            "no flash writes"
        );
        // A held move never runs as a one-shot manual action.
        drop(s);
        assert!(
            run_manual(
                &mut p,
                ManualOp::Hold(HoldMove::FilmForward),
                &mut log,
                &ctl
            )
            .is_err()
        );
    }

    #[test]
    fn slower_speeds_take_longer_per_pass() {
        use PrintDirection::*;
        for dir in [Bidirectional, Unidirectional] {
            let [h, m, l] = PrintSpeed::ALL.map(|sp| secs_per_pass_at(dir, sp));
            assert_eq!(h, secs_per_pass(dir));
            assert!(h < m && m < l, "{dir:?}: {h} {m} {l}");
        }
        // Bidirectional ≈ 1.36× and 1.95× (CAPTURE012 §3).
        let r = secs_per_pass_at(Bidirectional, PrintSpeed::Low) / secs_per_pass(Bidirectional);
        assert!((1.9..2.0).contains(&r), "{r}");
    }

    #[test]
    fn cleans_during_a_print() {
        assert_eq!(cleans_during(600, 0, 0), (0, None), "off");
        assert_eq!(cleans_during(50, 0, 800), (0, None), "not due in this job");
        // Capture 012 job 3: 764 before, 50 passes: due after pass 36.
        assert_eq!(cleans_during(50, 764, 800), (1, Some(36)));
        assert_eq!(cleans_during(2000, 0, 800), (2, Some(800)));
        assert_eq!(
            cleans_during(1600, 0, 800),
            (1, Some(800)),
            "none after the last pass"
        );
        assert_eq!(
            cleans_during(10, 900, 800),
            (1, Some(1)),
            "overdue: at once"
        );
        assert!(CLEAN_EVERY_CHOICES.contains(&DEFAULT_CLEAN_EVERY_PASSES));
        assert_eq!(
            crate::prefs::Prefs::default().clean_every_passes,
            800,
            "Colorbox's 800 by default"
        );
    }

    #[test]
    fn the_plan_carries_the_speed_into_every_pass() {
        let items = [item(solid(200, 100), 5.0, 8.0, 20.0)];
        let w = |speed| {
            weave_sheet(
                compose_sheet(&items, 100.0, false).unwrap(),
                opendtf_protocol::pass::DEFAULT_ORIGIN,
                WeaveParams::default().with_speed(speed),
                13_000,
            )
        };
        let high = w(PrintSpeed::High);
        let low = w(PrintSpeed::Low);
        assert_eq!(low.plan.speed, PrintSpeed::Low);
        assert!(low.passes.iter().all(|(_, p)| p.speed == PrintSpeed::Low));
        assert_eq!(high.passes.len(), low.passes.len());
        assert_eq!(high.feeds, low.feeds, "the weave doesn't change");
        assert!(low.plan.est_secs > high.plan.est_secs);
        assert_eq!(low.plan.weave().speed, PrintSpeed::Low);
    }
    use image::Rgba;
    use opendtf_protocol::job::pixel;

    #[test]
    fn freeform_items_print_at_their_box() {
        // A 100 × 100 px square sized 40 mm wide, 10 mm tall (unlocked, not
        // stretched yet): the job is 40 mm × 10 mm.
        let mut it = item(solid(100, 100), 0.0, 0.0, 40.0);
        it.h_mm = 10.0;
        let job = compose_sheet(&[it], 330.0, false).unwrap();
        let w_px = (40.0f32 / 25.4 * DPI_X as f32).round() as u32;
        let h_rows = (10.0f32 / 25.4 * DPI_Y as f32).round() as u32;
        assert_eq!(job.header.width_px, w_px);
        assert_eq!(
            job.header.rows,
            h_rows + DEFAULT_WHITE_SHIFT_ROWS,
            "rows: the item plus the white shift"
        );
        // Already in proportion: the same image comes back.
        let img = solid(80, 20);
        assert!(Arc::ptr_eq(&fit_image(&img, 40.0, 10.0), &img));
        assert_eq!(fit_image(&img, 40.0, 20.0).dimensions(), (80, 40));
    }

    fn solid(w: u32, h: u32) -> Arc<RgbaImage> {
        Arc::new(RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 255])))
    }

    fn item(img: Arc<RgbaImage>, x_mm: f32, y_mm: f32, w_mm: f32) -> SheetItem {
        let h_mm = w_mm * img.height() as f32 / img.width().max(1) as f32;
        SheetItem {
            image: img,
            x_mm,
            y_mm,
            w_mm,
            h_mm,
            settings: Settings {
                width_mm: w_mm,
                ..Default::default()
            },
            name: String::new(),
        }
    }

    /// Inked column range of channel `c` over the given rows.
    fn cols(h: &JobHeader, data: &[u8], c: u32, rows: std::ops::Range<u32>) -> Option<(u32, u32)> {
        let job = Job { header: *h, data };
        let mut out: Option<(u32, u32)> = None;
        for y in rows {
            for x in 0..h.width_px {
                if pixel(job.row(c, y), x, 2) != 0 {
                    out = Some(out.map_or((x, x), |(a, b)| (a.min(x), b.max(x))));
                }
            }
        }
        out
    }

    fn inked_rows(h: &JobHeader, data: &[u8], c: u32) -> (u32, u32) {
        let job = Job { header: *h, data };
        let ys: Vec<u32> = (0..h.rows)
            .filter(|&y| job.row(c, y).iter().any(|&b| b != 0))
            .collect();
        (ys[0], *ys.last().unwrap())
    }

    #[test]
    fn two_items_compose_shift_and_weave() {
        // A: 20 × 10 mm at (5, 8) mm; B: 10 × 10 mm at (30, 15) mm. Roll 100 mm.
        let items = [
            item(solid(200, 100), 5.0, 8.0, 20.0),
            item(solid(100, 100), 30.0, 15.0, 10.0),
        ];
        let sheet = compose_sheet(&items, 100.0, false).unwrap();
        let h = sheet.header;
        let px = |mm: f32| mm_px(mm, DPI_X) as u32;
        let py = |mm: f32| mm_px(mm, DPI_Y) as u32;
        // The job starts at A's left edge (5 mm in on the sheet: `left`, added
        // to the print origin, so A prints 5 mm past the print start); width
        // reaches B's right edge. Rows = A's top .. B's bottom + 12 pad.
        let l = px(5.0);
        assert_eq!(sheet.left, l);
        assert_eq!(h.width_px, px(30.0) + px(10.0) - l);
        let pad = DEFAULT_WHITE_SHIFT_ROWS;
        assert_eq!(h.rows, py(15.0) + py(10.0) - py(8.0) + pad);
        // White (solid under opaque art) lands exactly on each item's rect.
        let (w0, w1) = inked_rows(&h, &sheet.data, W);
        assert_eq!((w0, w1), (pad, h.rows - 1));
        let a_rows = pad..pad + py(10.0);
        let b_rows = pad + py(10.0) + 10..h.rows; // below A: only B
        let w_a = cols(&h, &sheet.data, W, a_rows.start..a_rows.start + 50).unwrap();
        assert_eq!(w_a, (0, px(20.0) - 1));
        let w_b = cols(&h, &sheet.data, W, b_rows.clone()).unwrap();
        assert_eq!(w_b, (px(30.0) - l, px(30.0) - l + px(10.0) - 1));
        // Black ink sits inside each rect, close to its edges.
        let k_b = cols(&h, &sheet.data, 0, b_rows.clone()).unwrap();
        assert!(k_b.0 >= px(30.0) - l && k_b.0 < px(30.0) - l + 8, "{k_b:?}");
        assert!(k_b.1 < px(40.0) - l && k_b.1 + 8 > px(40.0) - l, "{k_b:?}");
        let (k0, _) = inked_rows(&h, &sheet.data, 0);
        assert!(k0 >= pad && k0 < pad + 8);

        // Mirrored: each design flipped in its own box, the layout kept:
        // the same rects at the same place, the same left offset.
        let m = compose_sheet(&items, 100.0, true).unwrap();
        assert_eq!((m.header.width_px, m.left), (h.width_px, l));
        let w_bm = cols(&m.header, &m.data, W, b_rows.clone()).unwrap();
        assert_eq!(w_bm, w_b, "B's white stays in its box");

        // Shift + weave: W moves up by 12 rows, color stays; passes exist.
        let mut shifted = sheet.data.clone();
        shift_channel_up(&h, &mut shifted, W, DEFAULT_WHITE_SHIFT_ROWS);
        assert_eq!(inked_rows(&h, &shifted, W), (w0 - 12, w1 - 12));
        assert_eq!(inked_rows(&h, &shifted, 0), inked_rows(&h, &sheet.data, 0));
        let prep = weave_sheet(
            sheet,
            opendtf_protocol::pass::DEFAULT_ORIGIN,
            WhiteVolume::Normal,
            13_000,
        );
        let plan = &prep.plan;
        assert!(plan.passes > 0);
        assert_eq!(prep.passes.len(), plan.passes);
        assert_eq!(prep.feeds.len(), plan.passes);
        assert!(plan.printable(), "{:?}", plan.blocker);
        assert!(plan.max_target <= 13_000);
        assert_eq!(plan.max_travel, 13_000);
        assert!(plan.min_target >= 40);
        // Streamed: peak memory is the sheet plus a few passes, not all.
        let largest = prep
            .passes
            .iter()
            .map(|g| g.1.columns() as u64 * 720)
            .max()
            .unwrap();
        assert_eq!(
            plan.buffer_bytes,
            h.data_len() + largest * opendtf_usb::one_pass::PEAK_HOST_PASSES as u64
        );
        // The geometry is the weave's own, pass for pass.
        let job = Job {
            header: h,
            data: &shifted,
        };
        let enc: Vec<(u32, Pass)> = weave::encode_with(&job, WhiteVolume::Normal)
            .into_iter()
            .map(|mut p| {
                // The art keeps its place: item A's left edge, 5 mm in from
                // the sheet's home edge, fires 5 mm past the print start.
                p.pass.origin = opendtf_protocol::pass::DEFAULT_ORIGIN + mm_px(5.0, DPI_X) as i32;
                (p.n, p.pass)
            })
            .collect();
        assert_eq!(prep.passes, enc);
        assert!(
            plan.film_mm > 15.0 && plan.film_mm < 60.0,
            "{}",
            plan.film_mm
        );
        assert_eq!(plan.white_volume, WhiteVolume::Normal);

        // Double white volume: same sheet, finer weave, ≈ 2.5× the passes and
        // time, about the same film used.
        let again = compose_sheet(&items, 100.0, false).unwrap();
        let dbl = weave_sheet(
            again,
            opendtf_protocol::pass::DEFAULT_ORIGIN,
            WhiteVolume::Double,
            13_000,
        );
        let dp = &dbl.plan;
        assert_eq!(dp.white_volume, WhiteVolume::Double);
        assert!(dp.printable(), "{:?}", dp.blocker);
        assert_eq!(dbl.passes.len(), dp.passes);
        assert_eq!(dbl.feeds.len(), dp.passes);
        let ratio = dp.passes as f64 / plan.passes as f64;
        assert!((2.2..=3.2).contains(&ratio), "{ratio}");
        // Time is per pass on top of the fixed set-up.
        assert_eq!(dp.est_secs, dp.passes as f64 * SECS_PER_PASS + SETUP_SECS);
        assert!(dp.est_secs - SETUP_SECS > (plan.est_secs - SETUP_SECS) * 2.0);
        assert!(
            (dp.film_mm - plan.film_mm).abs() < 5.0,
            "{} {}",
            dp.film_mm,
            plan.film_mm
        );
        assert!(dbl.feeds.iter().all(|&f| f <= Y_MAX_PASS_FEED_STEPS));
    }

    #[test]
    fn feather_direction_and_cutter_change_the_plan() {
        let items = [item(solid(200, 100), 5.0, 8.0, 20.0)];
        let w = |weave: WeaveParams| {
            weave_sheet(
                compose_sheet(&items, 100.0, false).unwrap(),
                opendtf_protocol::pass::DEFAULT_ORIGIN,
                weave,
                13_000,
            )
        };
        let std = w(WeaveParams::default());
        let fine = w(WeaveParams::new(
            WeaveStep::Fine,
            WhiteVolume::Normal,
            PrintDirection::Bidirectional,
        ));
        let dbl = w(WeaveParams::white(WhiteVolume::Double));
        // Fine = the double-white geometry with normal white: the same passes
        // and directions. (A pass's x extent follows the dots it prints, and
        // double white prints the white twice, so x0/x1 may differ.)
        let shape = |p: &[(u32, opendtf_protocol::pass::Pass)]| {
            p.iter().map(|(n, g)| (*n, g.direction)).collect::<Vec<_>>()
        };
        assert_eq!(shape(&fine.passes), shape(&dbl.passes));
        assert_eq!(fine.feeds, dbl.feeds);
        assert_eq!(fine.plan.feather, WeaveStep::Fine);
        assert_eq!(fine.plan.step_rows(), 16);
        let ratio = fine.plan.passes as f64 / std.plan.passes as f64;
        assert!((2.2..=3.2).contains(&ratio), "{ratio}");
        // Unidirectional: the same passes and feeds, all away, 1.75× per pass.
        let uni = w(WeaveParams::new(
            WeaveStep::Standard,
            WhiteVolume::Normal,
            PrintDirection::Unidirectional,
        ));
        assert!(uni.plan.printable(), "{:?}", uni.plan.blocker);
        assert_eq!(uni.feeds, std.feeds);
        assert_eq!(
            uni.passes.iter().map(|p| p.0).collect::<Vec<_>>(),
            std.passes.iter().map(|p| p.0).collect::<Vec<_>>()
        );
        assert!(
            uni.passes
                .iter()
                .all(|p| p.1.direction == opendtf_protocol::motion::Direction::Away)
        );
        assert!(
            (uni.plan.est_secs
                - (uni.plan.passes as f64 * SECS_PER_PASS * UNI_FACTOR + SETUP_SECS))
                .abs()
                < 1e-9
        );
        // The automatic cutter adds its time and net 40 mm of film.
        let mut cut = w(WeaveParams::default());
        cut.set_auto_cut(true);
        assert!(cut.plan.auto_cut);
        assert!((cut.plan.est_secs - std.plan.est_secs - 25.0).abs() < 1e-9);
        assert!((cut.plan.film_mm - std.plan.film_mm - 40.0).abs() < 1e-9);
        cut.set_auto_cut(false);
        assert_eq!(cut.plan.est_secs, std.plan.est_secs);
        // Never on the nozzle check.
        let mut nc = nozzle_check_job();
        nc.set_auto_cut(true);
        assert!(!nc.plan.auto_cut);
    }

    #[test]
    fn left_heavy_art_is_mirrored_in_the_job_when_mirror_is_on() {
        // Opaque left quarter, transparent elsewhere; item fills a 20 mm roll.
        let img = Arc::new(RgbaImage::from_fn(80, 20, |x, _| {
            Rgba([0, 0, 0, if x < 20 { 255 } else { 0 }])
        }));
        let roll = 20.0;
        let full = mm_px(roll, DPI_X) as u32;
        let plain = compose_sheet(&[item(img.clone(), 0.0, 0.0, roll)], roll, false).unwrap();
        let (a, b) = cols(&plain.header, &plain.data, W, 12..40).unwrap();
        assert!(
            a == 0 && b < full / 4 + 8,
            "unmirrored ink on the left: {a}..{b}"
        );
        let m = compose_sheet(&[item(img, 0.0, 0.0, roll)], roll, true).unwrap();
        let (a, b) = cols(&m.header, &m.data, W, 12..40).unwrap();
        assert!(
            b == full - 1 && a + 8 > full - full / 4,
            "mirrored ink on the right: {a}..{b} of {full}"
        );
        let k = cols(&m.header, &m.data, 0, 12..40).unwrap();
        assert!(k.0 + 10 > full - full / 4, "color mirrored too: {k:?}");
    }

    #[test]
    fn the_home_end_is_the_sheets_left_edge() {
        assert_eq!(home_side(), "left");
    }

    /// Art with black in its top-left quarter only, and a thin cyan line
    /// down its right edge (so the job's rows span the whole box).
    fn corner_art() -> Arc<RgbaImage> {
        Arc::new(RgbaImage::from_fn(80, 80, |x, y| {
            if x < 40 && y < 40 {
                Rgba([0, 0, 0, 255])
            } else if x >= 78 {
                Rgba([0, 255, 255, 255])
            } else {
                Rgba([0, 0, 0, 0])
            }
        }))
    }

    /// Where most of the K ink of a composed sheet sits in the job's box:
    /// ("left" | "right", "top" | "bottom"), from the mean of its dots.
    fn ink_corner(sheet: &SheetJob) -> (&'static str, &'static str) {
        let h = sheet.header;
        let pad = DEFAULT_WHITE_SHIFT_ROWS;
        let job = Job {
            header: h,
            data: &sheet.data,
        };
        let (mut n, mut sx, mut sy) = (0u64, 0u64, 0u64);
        for y in pad..h.rows {
            for (bi, &byte) in job.row(0, y).iter().enumerate() {
                for k in 0..4u32 {
                    if (byte >> (6 - 2 * k)) & 3 != 0 {
                        n += 1;
                        sx += bi as u64 * 4 + k as u64;
                        sy += (y - pad) as u64;
                    }
                }
            }
        }
        assert!(n > 0, "no K ink");
        let (mx, my) = (sx / n, sy / n);
        let x = if mx < h.width_px as u64 / 2 {
            "left"
        } else {
            "right"
        };
        let y = if my < (h.rows - pad) as u64 / 2 {
            "top"
        } else {
            "bottom"
        };
        (x, y)
    }

    /// Mirror flips each design in its own box (Colorbox): the layout
    /// stays, the corner moves to the other side. `image_rotation = 180`
    /// (no built-in profile uses it since 1.12.10) also turns each design
    /// in place and prints the sheet bottom-first.
    #[test]
    fn each_design_is_mirrored_and_turned_in_its_own_box() {
        let it = item(corner_art(), 60.0, 0.0, 40.0);
        let at = |mirror, rotate| {
            let mut sheet = compose_sheet_with(
                std::slice::from_ref(&it),
                330.2,
                mirror,
                rotate,
                PrintMode::default(),
            )
            .unwrap();
            if rotate {
                rows_bottom_first(&mut sheet);
            }
            (sheet.left, ink_corner(&sheet))
        };
        let left = mm_px(60.0, DPI_X) as u32;
        // The Pro.
        assert_eq!(at(false, false), (left, ("left", "top")), "as on screen");
        assert_eq!(
            at(true, false),
            (left, ("right", "top")),
            "mirrored in place"
        );
        // image_rotation = 180: turned half a turn on top of the mirror.
        assert_eq!(at(false, true), (left, ("right", "bottom")), "turned");
        assert_eq!(
            at(true, true),
            (left, ("left", "bottom")),
            "flipped top to bottom"
        );
    }

    /// The original M1630 prints the top of the canvas first, like the Pro:
    /// the same composed rows, mirrored or not (the corner art's ink stays
    /// at the top, the rows go out top first).
    #[test]
    fn the_original_prints_the_top_first_like_the_pro() {
        use opendtf_protocol::model::PrinterModel::{Original, Pro};
        assert_eq!(Original.image_rotation(), 0);
        let it = item(corner_art(), 60.0, 0.0, 40.0);
        for mirror in [false, true] {
            let sheet = |model: opendtf_protocol::model::PrinterModel| {
                let weave = WeaveParams::white(WhiteVolume::Normal).with_model(model);
                let rotate = weave.model.image_rotation() == 180;
                compose_sheet_with(std::slice::from_ref(&it), 330.2, mirror, rotate, weave.mode)
                    .unwrap()
            };
            let (p, o) = (sheet(Pro), sheet(Original));
            assert_eq!(p.data, o.data, "mirror {mirror}");
            assert_eq!(ink_corner(&o), ink_corner(&p));
            assert_eq!(ink_corner(&o).1, "top");
        }
    }

    /// A design centered on the 13 in roll prints centered on the film:
    /// its middle column fires at the print start + half the roll, on the
    /// Pro and the original, mirrored or not.
    #[test]
    fn a_centered_design_prints_centered() {
        use opendtf_protocol::model::PrinterModel::{Original, Pro};
        let roll = 330.2;
        let w = 50.8;
        let it = item(corner_art(), (roll - w) / 2.0, 5.0, w);
        for model in [Pro, Original] {
            for mirror in [false, true] {
                let weave = WeaveParams::white(WhiteVolume::Normal).with_model(model);
                let prep = prepare_with(
                    std::slice::from_ref(&it),
                    roll,
                    mirror,
                    105.0,
                    weave,
                    13_900,
                )
                .unwrap();
                assert!(prep.plan.printable(), "{:?}", prep.plan.blocker);
                let origin =
                    opendtf_protocol::pass::margin_mm_to_origin(105.0) + model.origin_offset();
                let p = prep.passes.iter().find(|g| g.1.columns() > 0).unwrap().1;
                let mid = p.print_origin() as f64 + mm_px(w, DPI_X) as f64 / 2.0;
                let want = origin as f64 + mm_px(roll, DPI_X) as f64 / 2.0;
                assert!(
                    (mid - want).abs() <= 1.0,
                    "{model:?} mirror {mirror}: {mid} vs {want}"
                );
            }
        }
    }

    /// Past the reachable travel, the print is refused with a message that
    /// names the item and says how far to move it: never shifted or clamped.
    /// (The 2026-12-18 case: a 12.5 in photo that needed 13 605 counts.)
    #[test]
    fn a_design_past_the_far_edge_is_refused_with_how_far_to_move_it() {
        // Its home-ward pre-roll: left + 13 621 counts (the pass's own math).
        let left = 13_605 - 13_621 + 207;
        let mut it = item(corner_art(), left as f32 / 720.0 * 25.4, 0.0, 12.5 * 25.4);
        it.image = Arc::new(RgbaImage::from_pixel(250, 50, Rgba([0, 0, 0, 255])));
        it.h_mm = it.w_mm / 5.0;
        it.name = "photo.jpg".into();
        let prep = prepare_with(&[it], 330.2, false, 105.0, WhiteVolume::Normal, 13_600).unwrap();
        assert!(
            (13_605..=13_606).contains(&prep.plan.max_target),
            "{}",
            prep.plan.max_target
        );
        assert!(!prep.plan.printable());
        let b = prep.plan.blocker.expect("refused");
        assert!(
            b.starts_with("Too close to the far edge for this printer: move “photo.jpg”"),
            "{b}"
        );
        assert!(
            b.contains(
                "move “photo.jpg” 0.01 in toward the home side, or measure your \
                 carriage travel (Settings › Printers › Calibration › Measure…)."
            ),
            "{b}"
        );
    }

    #[test]
    fn empty_and_transparent_sheets_are_refused() {
        assert!(compose_sheet(&[], 300.0, true).is_err());
        let clear = Arc::new(RgbaImage::from_pixel(50, 50, Rgba([0, 0, 0, 0])));
        let e = compose_sheet(&[item(clear, 5.0, 5.0, 20.0)], 300.0, true)
            .err()
            .unwrap();
        assert!(e.contains("Nothing on the sheet would print"), "{e}");
    }

    #[test]
    fn wide_sheets_are_blocked_with_a_clear_message() {
        // 320 mm wide at 105 mm margin: beyond the 13 000-count limit (~302 mm).
        let items = [item(solid(320, 20), 5.0, 5.0, 320.0)];
        let prep = prepare_with(&items, 330.0, false, 105.0, WhiteVolume::Normal, 13_000).unwrap();
        let b = prep.plan.blocker.clone().expect("blocked");
        assert!(
            b.contains("Too wide") && b.contains("narrow the artwork"),
            "{b}"
        );
        assert!(b.contains("limit 13000") && b.contains("Measure…"), "{b}");
        assert!(
            matches!(prep.source, Source::None),
            "no job kept for a blocked plan"
        );
        assert!(prep.plan.passes > 0);
        assert!(start(prep, None).is_err(), "a blocked plan never starts");
    }

    #[test]
    fn a_full_13_inch_sheet_needs_a_calibrated_travel() {
        // 13" (330.2 mm) of ink from the home end, 105 mm margin.
        let items = [item(solid(330, 6), 0.0, 0.0, 330.2)];
        let blocked =
            prepare_with(&items, 330.2, false, 105.0, WhiteVolume::Normal, 13_000).unwrap();
        assert!(!blocked.plan.printable());
        let p = &blocked.plan;
        assert!(
            (13_700..=13_786).contains(&p.max_target),
            "{}",
            p.max_target
        );
        // After `travel-test` saved 13 786 (¼" before the end): printable.
        let ok = prepare_with(&items, 330.2, false, 105.0, WhiteVolume::Normal, 13_786).unwrap();
        assert!(ok.plan.printable(), "{:?}", ok.plan.blocker);
        assert_eq!(ok.plan.max_travel, 13_786);
        // A profile above the ceiling is clamped to 13 900.
        let hi = prepare_with(&items, 330.2, false, 105.0, WhiteVolume::Normal, 20_000).unwrap();
        assert_eq!(hi.plan.max_travel, 13_900);
    }

    #[test]
    fn log_lines_drive_progress_and_errors_get_hints() {
        assert_eq!(pass_done("pass 37/100: -> 900 cols"), Some(37));
        assert_eq!(pass_done("  pass 1/8: <- 2 cols"), Some(1));
        assert_eq!(pass_done("parked at 3"), None);
        let e = explain("check failed: printer is not idle (run `opendtf init` first)");
        assert!(e.contains("Start printer") && e.contains("`opendtf init`"));
        let e = explain("check failed: carriage at 400: run `opendtf park` first");
        assert!(e.contains("isn't at home"));
    }

    /// Run a job on the worker that panics with the carriage out and the
    /// head uncapped; `reopen` gives the recovery its printer.
    fn panic_on_the_worker(
        reopen: Option<Recover>,
    ) -> (opendtf_usb::sim_wire::SimHandle, Result<f64, String>) {
        use opendtf_usb::sim_wire::sim_printer;
        let (mut p, sim) = sim_printer(13_000);
        let progress = spawn_worker(
            "opendtf-panic-test",
            1,
            None,
            false,
            |_, _| {},
            move |log, ctl| {
                run_manual(&mut p, ManualOp::Jog(60.0), log, ctl)?;
                panic!("test: a bug in the job");
            },
            reopen,
        )
        .unwrap();
        let t = Instant::now();
        loop {
            let p = progress.lock().unwrap().clone();
            if let Some(r) = p.finished {
                assert_eq!(p.control.phase(), Phase::Ended);
                return (sim, r);
            }
            assert!(t.elapsed() < std::time::Duration::from_secs(60), "hung");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn a_panic_on_the_worker_returns_home_caps_and_reports() {
        use opendtf_usb::sim_wire::SimWire;
        let shared: Arc<Mutex<Option<opendtf_usb::sim_wire::SimHandle>>> = Default::default();
        let handle = shared.clone();
        // The recovery opens "the printer" again: the same simulated board.
        let reopen: Recover = Box::new(move |log| {
            let sim = handle.lock().unwrap().clone().expect("sim");
            let limits = opendtf_protocol::motion::print_limits(13_000);
            let mut p =
                opendtf_usb::printer::Printer::with_wire(Box::new(SimWire::new(sim)), limits);
            crate::safety::recover_on(&mut p, log).map(|_| ())
        });
        // The worker needs the handle before the panic: hand it over first.
        use opendtf_usb::sim_wire::sim_printer;
        let (mut p, sim) = sim_printer(13_000);
        *shared.lock().unwrap() = Some(sim.clone());
        let progress = spawn_worker(
            "opendtf-panic-test",
            1,
            None,
            false,
            |_, _| {},
            move |log, ctl| {
                run_manual(&mut p, ManualOp::Jog(60.0), log, ctl)?;
                assert!(!ctl.cancel_requested());
                panic!("test: a bug in the job");
            },
            Some(reopen),
        )
        .unwrap();
        let t = Instant::now();
        let r = loop {
            if let Some(r) = progress.lock().unwrap().finished.clone() {
                break r;
            }
            assert!(t.elapsed() < std::time::Duration::from_secs(60), "hung");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        let e = r.unwrap_err();
        assert!(e.contains("returned home and capped"), "{e}");
        assert!(e.contains("a bug in the job"), "{e}");
        let sim = sim.lock().unwrap();
        assert!(sim.safe_at_rest().is_ok(), "{:?}", sim.safe_at_rest());
        assert!(sim.x.abs() < 20.0, "home: {}", sim.x);
    }

    #[test]
    fn a_panic_with_no_way_to_recover_says_switch_off_and_leaves_the_pump_off() {
        let (sim, r) = panic_on_the_worker(None);
        let e = r.unwrap_err();
        assert!(e.contains("Switch the printer off"), "{e}");
        // The job's connection dropped on the way out: pump off.
        assert!(!sim.lock().unwrap().pump_on());
    }

    /// FNV-1a, for locking sheet and pass bytes.
    fn fnv(h: u64, bytes: &[u8]) -> u64 {
        bytes
            .iter()
            .fold(h, |h, &b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
    }

    /// A deterministic "photo": smooth gradients, hashed noise, a hard
    /// black/white block, a transparent hole and a soft alpha edge.
    fn golden_art(w: u32, h: u32, seed: u32) -> Arc<RgbaImage> {
        Arc::new(RgbaImage::from_fn(w, h, |x, y| {
            let n = ((x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503) ^ seed) >> 13) as u8;
            let (r, g, b) = if x < w / 6 && y < h / 3 {
                let v = if (x / 4 + y / 4) % 2 == 0 { 0 } else { 255 };
                (v, v, v)
            } else {
                (
                    (x * 255 / w) as u8 ^ (n & 15),
                    (y * 255 / h) as u8,
                    n.wrapping_add(seed as u8),
                )
            };
            let (cx, cy) = (x as i64 - w as i64 / 2, y as i64 - h as i64 / 2);
            let a = if cx * cx + cy * cy < (w as i64 / 8).pow(2) {
                0
            } else if x + 6 >= w {
                ((w - x) * 40) as u8
            } else {
                255
            };
            Rgba([r, g, b, a])
        }))
    }

    /// The items of [`sheet_output_is_locked`]: several overlapping items
    /// covering every white mode, small/large drops, halftoned white,
    /// knockout, inflation and an ICC profile.
    fn golden_items() -> Vec<SheetItem> {
        use opendtf_rip::underbase::{SpotPlane, WhiteMode, WhiteScreen, WhiteShape};
        let mut items = Vec::new();
        let mut add = |img: Arc<RgbaImage>, x: f32, y: f32, w: f32, f: &dyn Fn(&mut Settings)| {
            let mut it = item(img, x, y, w);
            f(&mut it.settings);
            items.push(it);
        };
        // Default app settings (M1630, large drops, knockout).
        add(golden_art(240, 160, 1), 2.0, 3.0, 24.0, &|_| {});
        // Dark-shirt mode, strong knockout, spread, halftoned white (dots).
        add(golden_art(200, 200, 2), 20.0, 10.0, 18.0, &|s| {
            s.dark_reduce = 0.6;
            s.black_knockout = 0.3;
            s.inflate_px = 3;
            s.white_screen = Some(WhiteScreen::default());
        });
        // Fill-all, small drops only, ink volumes, choke.
        add(golden_art(180, 120, 3), 45.0, 2.0, 15.0, &|s| {
            s.white_mode = WhiteMode::FillAll;
            s.large_drops = false;
            s.dot_max = 0.6;
            s.ink_volume = [10, -20, 0, 30];
            s.inflate_px = -2;
        });
        // Gradient modes and FM / line white screens.
        add(golden_art(160, 160, 4), 5.0, 30.0, 14.0, &|s| {
            s.white_mode = WhiteMode::GradientPositive;
            s.white_screen = Some(WhiteScreen {
                shape: WhiteShape::Fm,
                coverage: 0.5,
                ..Default::default()
            });
        });
        add(golden_art(160, 100, 5), 22.0, 32.0, 14.0, &|s| {
            s.white_mode = WhiteMode::GradientNegative;
            s.white_screen = Some(WhiteScreen {
                shape: WhiteShape::Lines,
                solid_edge_px: 0,
                ..Default::default()
            });
        });
        // Inverse white.
        add(golden_art(120, 120, 6), 40.0, 25.0, 12.0, &|s| {
            s.white_mode = WhiteMode::Inverse;
        });
        // Spot white channel, inverted.
        let spot =
            image::GrayImage::from_fn(100, 80, |x, y| image::Luma([((x * 3 + y * 5) % 256) as u8]));
        let spot = SpotPlane(Arc::new(spot));
        add(golden_art(100, 80, 7), 56.0, 30.0, 10.0, &move |s| {
            s.white_mode = WhiteMode::SpotChannel;
            s.spot_white = Some(spot.clone());
            s.spot_invert = true;
        });
        // ICC color management (generic synthetic printer profile).
        add(golden_art(140, 140, 8), 60.0, 4.0, 12.0, &|s| {
            let printer = Arc::new(opendtf_rip::color::synthetic::generic_printer());
            s.color = Some(opendtf_rip::color::ColorOptions::new(printer));
            s.dot_max = 1.0;
        });
        items
    }

    #[test]
    fn sheets_beyond_a_quarter_of_the_ram_are_refused_before_allocating() {
        let max = sheet_max_bytes();
        assert!(max >= 1 << 30);
        if let Some(ram) = opendtf_rip::par::physical_memory() {
            assert!(max <= (ram / 4).max(1 << 30));
        }
        // Two small items far apart: the sheet between them is too long.
        let far = max as f32 / 11_700.0 / DPI_Y as f32 * 25.4 * 1.1;
        let items = [
            item(solid(10, 10), 0.0, 0.0, 330.0),
            item(solid(10, 10), 0.0, far, 330.0),
        ];
        let e = compose_sheet(&items, 330.2, true).err().expect("refused");
        assert!(
            e.contains("too long for this computer's memory") && e.contains("shorter sheets"),
            "{e}"
        );
    }

    /// Timing and memory of a 13 × 40 in sheet of four 13 × 10 in photos
    /// (300 ppi): `cargo test --release -p opendtf-app --bins
    /// compose_photo_sheet -- --ignored --nocapture`, under `/usr/bin/time -l`
    /// for peak memory.
    #[test]
    #[ignore]
    fn compose_photo_sheet() {
        let w_mm = 13.0 * 25.4;
        let items: Vec<SheetItem> = (0..4)
            .map(|i| {
                let img = golden_art(3900, 3000, i);
                let mut it = item(img, 0.0, 0.0, w_mm);
                it.y_mm = i as f32 * it.h_mm;
                it
            })
            .collect();
        let t = Instant::now();
        let sheet = compose_sheet(&items, w_mm, true).unwrap();
        let secs = t.elapsed().as_secs_f64();
        let h = sheet.header;
        let hash = fnv(fnv(0xcbf2_9ce4_8422_2325, &h.encode()), &sheet.data);
        println!(
            "compose_sheet 13x40 in (4 photos): {secs:.2} s, {} x {} px, fnv {hash:#018x}",
            h.width_px, h.rows
        );
    }

    /// Hashes of [`sheet_output_is_locked`]: the composed sheet (header +
    /// data) and the woven passes at normal and double white. Locked before
    /// the RIP was parallelized: print output must stay byte-identical.
    ///
    /// 1.11.2: mirror flips each design in its own box (as Colorbox does)
    /// instead of the whole sheet, so this mirrored sheet's hashes are new
    /// (they were 0xfe98_17cd_b7b2_083a, 0xa817_8313_436f_7343,
    /// 0xdb60_6d80_2c46_0631). [`SHEET_UNMIRRORED`] pins mirror off, which
    /// didn't change.
    const SHEET_LOCKED: [u64; 3] = [
        0xdca2_e44b_9400_7843,
        0x0213_0af7_2610_c63a,
        0x8af6_c31e_a9fa_500a,
    ];

    /// [`SHEET_LOCKED`]'s sheet with smooth outlines (1.12.5).
    const SHEET_SMOOTH: u64 = 0xf2b8_2c77_2944_b5ff;

    /// The same sheet composed with mirror off, from before 1.11.2.
    const SHEET_UNMIRRORED: u64 = 0x3466_c8ee_87ea_e408;

    /// Encoder count of the last drop the K row fires in a prepared job
    /// (away passes; K fires job column c at the pass's print origin + c,
    /// the other rows `ROW_OFFSET[r]` later, so a logged fire window ends
    /// at that drop + 1 + SPAN (562) plus the pass's padding E).
    fn last_k_drop(prep: &Prepared) -> i32 {
        prep.passes
            .iter()
            .map(|(_, p)| p)
            .filter(|p| p.direction == opendtf_protocol::motion::Direction::Away)
            .map(|p| p.print_origin() + p.x1 as i32 - weave::E as i32 - 1)
            .max()
            .unwrap()
    }

    /// The owner's 2026-12-27 test (log 23:06:06Z / 23:06:52Z): a 13 in
    /// roll, print start 105 mm, the same 70.6 mm design (2.5 mm of
    /// transparent margin at the far side, 1.1 mm at the near side) aligned
    /// left, then right. The job keeps every drop on the sheet: the
    /// right-aligned design's last column is origin + 9 360 − 66 − 1 (its
    /// own margin), and its window ends SPAN + 2 + E past that, which is where
    /// the logged 12 850 came from. The ink past the film edge on the
    /// printer was an offset between the print start and the film edge,
    /// not ink past the sheet.
    #[test]
    fn the_owners_right_aligned_design_stays_on_the_sheet() {
        let mut img = RgbaImage::new(2001, 300);
        for (x, _, p) in img.enumerate_pixels_mut() {
            if (32..2001 - 66).contains(&x) {
                *p = Rgba([20, 120, 220, 255]);
            }
        }
        let img = Arc::new(img);
        let w_mm = 2001.0 / 720.0 * 25.4;
        let roll = 330.2;
        let run = |x_mm: f32| {
            let mut it = item(img.clone(), x_mm, 0.0, w_mm);
            it.name = "design.png".into();
            prepare_with(&[it], roll, false, 105.0, WhiteVolume::Normal, 13_900).unwrap()
        };
        let left = run(0.0);
        let first = left
            .passes
            .iter()
            .map(|(_, p)| p.fire_start())
            .min()
            .unwrap();
        assert_eq!(first, 2976 + 32 / 16 * 16, "job 1 starts at its ink");
        let right = run(roll - w_mm);
        assert!(
            right
                .plan
                .warnings
                .iter()
                .all(|w| !w.contains("past the film edge"))
        );
        // Its window's last column (rounded up to 16 columns at most): on
        // the sheet, never past origin + 9 360 − 1.
        let last = last_k_drop(&right);
        assert!(
            (2976 + 9360 - 66 - 1..2976 + 9360 - 66 - 1 + 16).contains(&last),
            "{last}"
        );
        assert!(last <= 2976 + 9359);
        let end = right
            .passes
            .iter()
            .filter(|(_, p)| p.direction == opendtf_protocol::motion::Direction::Away)
            .map(|(_, p)| p.fire_end())
            .max()
            .unwrap();
        assert_eq!(
            end - last_k_drop(&right),
            1 + opendtf_protocol::pass::SPAN as i32 + weave::E as i32 + 1
        );
    }

    /// A right-aligned design whose ink reaches its box edge: its last drop
    /// is the sheet's last column, origin + sheet width − 1, mirrored or not.
    #[test]
    fn a_right_aligned_designs_last_drop_is_the_sheets_last_column() {
        let img = Arc::new(RgbaImage::from_pixel(300, 100, Rgba([0, 0, 0, 255])));
        let w_mm = 300.0 / 720.0 * 25.4;
        for mirror in [false, true] {
            for roll in [330.2f32, 300.0] {
                let it = item(img.clone(), roll - w_mm, 0.0, w_mm);
                let prep =
                    prepare_with(&[it], roll, mirror, 105.0, WhiteVolume::Normal, 13_900).unwrap();
                let sheet_w = mm_px(roll, DPI_X) as i32;
                assert_eq!(
                    last_k_drop(&prep),
                    2976 + sheet_w - 1,
                    "roll {roll} mirror {mirror}"
                );
            }
        }
    }

    /// At 1080 the designs keep their places along the film: the second
    /// one's ink starts at its own y, in 1080 rows.
    #[test]
    fn designs_keep_their_places_along_the_film_at_1080() {
        use opendtf_protocol::mode::ML_720X1080;
        let img = Arc::new(RgbaImage::from_pixel(72, 72, Rgba([0, 0, 0, 255])));
        let items = [
            item(img.clone(), 0.0, 0.0, 2.54),
            item(img, 0.0, 25.4, 2.54),
        ];
        let sheet = compose_sheet_with(&items, 100.0, false, false, ML_720X1080).unwrap();
        let h = sheet.header;
        let pad = white_shift_rows(ML_720X1080) as usize;
        let stride = (h.row_bytes * h.channels) as usize;
        let inked = |y: usize| {
            sheet.data[y * stride..(y + 1) * stride]
                .iter()
                .any(|&b| b != 0)
        };
        let rows: Vec<usize> = (0..h.rows as usize).filter(|&y| inked(y)).collect();
        // 0.1 in tall (108 rows) at 0 and at 1 in (row 1080), after the pad.
        assert_eq!(rows.first(), Some(&pad));
        assert!(
            rows.contains(&(pad + 1080)) && !rows.contains(&(pad + 1079)),
            "{:?}",
            &rows[100..112]
        );
        assert_eq!(h.rows as usize, pad + 1080 + 108);
    }

    /// Art past either film edge is clipped there (never moved to fit, never
    /// printed past the film), and Preflight says how far it runs over.
    #[test]
    fn art_past_the_film_edge_is_clipped_and_named() {
        let img = Arc::new(RgbaImage::from_pixel(720, 100, Rgba([0, 0, 0, 255])));
        let w_mm = 25.4;
        let roll = 100.0;
        let sheet_w = mm_px(roll, DPI_X) as i32;
        // 0.55 in past the far edge.
        let mut it = item(img.clone(), roll - w_mm + 0.55 * 25.4, 0.0, w_mm);
        it.name = "logo.png".into();
        let prep = prepare_with(&[it], roll, true, 105.0, WhiteVolume::Normal, 13_900).unwrap();
        assert_eq!(last_k_drop(&prep), 2976 + sheet_w - 1);
        assert!(
            prep.plan
                .warnings
                .iter()
                .any(|w| w == "“logo.png” runs 0.55 in past the film edge; that part won't print."),
            "{:?}",
            prep.plan.warnings
        );
        // Hanging off the home-side edge: clipped at column 0, not shifted.
        let mut it = item(img.clone(), -0.25 * 25.4, 0.0, w_mm);
        it.name = "left.png".into();
        let prep = prepare_with(&[it], roll, false, 105.0, WhiteVolume::Normal, 13_900).unwrap();
        let first = prep
            .passes
            .iter()
            .map(|(_, p)| p.fire_start())
            .filter(|_| true)
            .min()
            .unwrap();
        assert_eq!(first, 2976);
        assert_eq!(last_k_drop(&prep), 2976 + 540 - 1, "0.75 in of it prints");
        assert!(
            prep.plan
                .warnings
                .iter()
                .any(|w| w.contains("“left.png” runs 0.25 in past the film edge"))
        );
    }

    /// Three drop sizes (the Pro's SML 720 × 1080) print end to end on the
    /// simulator: a VSD 1 sheet, the tiny drop on color only, the same
    /// 6-pass feeds as two drops, no violations, pump off.
    #[test]
    fn a_three_drop_sheet_prints_safely() {
        use opendtf_protocol::mode::SML_720X1080;
        use opendtf_protocol::model::PrinterModel;
        use opendtf_usb::sim_wire::sim_printer;
        let mut items = golden_items();
        for it in &mut items {
            it.settings.three_drops = true;
            it.settings.builtin_color = opendtf_rip::job::BuiltinColor::M1630ProSml1080;
        }
        let weave = WeaveParams::white(WhiteVolume::Normal)
            .with_model(PrinterModel::Pro)
            .with_mode(SML_720X1080);
        let prep = prepare_with(&items, 100.0, true, 105.0, weave, 13_000).unwrap();
        assert!(prep.plan.printable(), "{:?}", prep.plan.blocker);
        assert_eq!(prep.plan.mode, SML_720X1080);
        let Source::Sheet { header, data, .. } = &prep.source else {
            panic!("a sheet")
        };
        assert_eq!((header.dpi_y, header.passes, header.vsd), (1080, 6, 1));
        let job = Job {
            header: *header,
            data,
        };
        let has = |c: u32, v: u8| {
            (0..header.rows).any(|y| {
                (0..header.width_px).any(|x| opendtf_protocol::job::pixel(job.row(c, y), x, 2) == v)
            })
        };
        assert!((0..4).any(|c| has(c, 1)), "the tiny drop on color");
        assert!(!has(4, 1), "never on white");
        let (mut p, sim) = sim_printer(13_000);
        p.set_model(PrinterModel::Pro);
        run_on(&mut p, &prep, &mut |_| {}, &JobControl::new()).unwrap();
        drop(p);
        let s = sim.lock().unwrap();
        assert!(s.violations.is_empty(), "{:?}", s.violations);
        assert!(!s.pump_on());
        assert_eq!(s.passes_done.len(), prep.plan.passes);
        let feeds: Vec<u32> = s.feeds.iter().copied().filter(|&f| f > 0).collect();
        let cycle = [248u32, 250, 250, 248, 250, 210];
        assert!(
            feeds
                .windows(6)
                .any(|w| (0..6).any(|k| (0..6).all(|i| w[i] == cycle[(i + k) % 6]))),
            "{feeds:?}"
        );
    }

    /// A 720 × 1080 sheet prints end to end on the simulated printer, for
    /// the Pro and the original: a 6-pass job, the white shift the same
    /// distance (9 rows), the captured feeds, nothing outside the limits,
    /// pump off at the end.
    #[test]
    fn a_1080_sheet_prints_safely_with_the_captured_feeds() {
        use opendtf_protocol::mode::{ML_720X1080, ML_720X1440};
        use opendtf_protocol::model::PrinterModel;
        use opendtf_usb::sim_wire::sim_printer;
        assert_eq!(white_shift_rows(ML_720X1080), 9);
        assert_eq!(white_shift_rows(ML_720X1440), 12);
        for model in [PrinterModel::Pro, PrinterModel::Original] {
            let weave = WeaveParams::white(WhiteVolume::Normal)
                .with_model(model)
                .with_mode(ML_720X1080);
            let items = golden_items();
            let prep = prepare_with(&items, 100.0, true, 105.0, weave, 13_000).unwrap();
            assert!(prep.plan.printable(), "{:?}", prep.plan.blocker);
            assert_eq!(prep.plan.mode, ML_720X1080);
            if let Source::Sheet { header, .. } = &prep.source {
                assert_eq!((header.dpi_y, header.passes), (1080, 6));
            } else {
                panic!("a sheet");
            }
            // The same items at 1440 make about 4/3 the rows: more passes.
            let p1440 = prepare_with(
                &items,
                100.0,
                true,
                105.0,
                weave.with_mode(ML_720X1440),
                13_000,
            )
            .unwrap();
            assert!(
                p1440.plan.passes > prep.plan.passes,
                "{} vs {}",
                p1440.plan.passes,
                prep.plan.passes
            );
            let (mut p, sim) = sim_printer(13_000);
            p.set_model(model);
            sim.lock().unwrap().model = model;
            let mut log = |_: &str| {};
            run_on(&mut p, &prep, &mut log, &JobControl::new()).unwrap();
            drop(p);
            let s = sim.lock().unwrap();
            assert!(s.violations.is_empty(), "{model:?}: {:?}", s.violations);
            assert!(!s.pump_on(), "pump off");
            assert_eq!(s.passes_done.len(), prep.plan.passes);
            let feeds: Vec<u32> = s.feeds.iter().copied().filter(|&f| f > 0).collect();
            if model == PrinterModel::Pro {
                // Colorbox's SML720x1080 job (capture 019).
                let cycle = [248u32, 250, 250, 248, 250, 210];
                assert!(
                    feeds
                        .windows(6)
                        .any(|w| { (0..6).any(|k| (0..6).all(|i| w[i] == cycle[(i + k) % 6])) }),
                    "{feeds:?}"
                );
            }
            assert!(feeds.iter().all(|&f| f <= 260), "{model:?}: {feeds:?}");
        }
    }

    /// The composed sheet and its woven passes stay byte-identical.
    #[test]
    fn sheet_output_is_locked() {
        // 1.12.5 smooths outlines: with that off, every byte is as before.
        let mut items = golden_items();
        for it in &mut items {
            it.settings.smooth_edges = false;
        }
        let sheet = compose_sheet(&items, 100.0, true).unwrap();
        let h = sheet.header;
        let seed = 0xcbf2_9ce4_8422_2325u64;
        let sheet_hash = fnv(fnv(seed, &h.encode()), &sheet.data);
        let job = Job {
            header: h,
            data: &sheet.data,
        };
        let woven = |v: WhiteVolume| {
            weave::encode_with(&job, v).iter().fold(seed, |acc, p| {
                let acc = fnv(acc, &p.n.to_le_bytes());
                // The pass as 1.8.3 printed it (the Pro's model field, added
                // in 1.8.4, is left out so the lock still compares with it).
                let pass = format!("{:?}", p.pass).replace(", model: Pro", "");
                assert!(!pass.contains("model"), "{pass}");
                let acc = fnv(acc, pass.as_bytes());
                fnv(acc, &p.buf)
            })
        };
        let got = [
            sheet_hash,
            woven(WhiteVolume::Normal),
            woven(WhiteVolume::Double),
        ];
        assert_eq!(got, SHEET_LOCKED, "print output changed: {got:#018x?}");
        let plain = compose_sheet(&items, 100.0, false).unwrap();
        let plain_hash = fnv(fnv(seed, &plain.header.encode()), &plain.data);
        assert_eq!(plain_hash, SHEET_UNMIRRORED, "{plain_hash:#018x}");
        // With smooth outlines (the default): the golden art's cleared
        // circles are outlines, so their edges are new.
        let items = golden_items();
        let sheet = compose_sheet(&items, 100.0, true).unwrap();
        let sheet_hash = fnv(fnv(seed, &sheet.header.encode()), &sheet.data);
        assert_eq!(sheet_hash, SHEET_SMOOTH, "{sheet_hash:#018x}");
    }
}
