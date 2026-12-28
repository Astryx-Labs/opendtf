//! The hot folder (Settings → Hot folder): artwork saved into a watched
//! folder becomes a new sheet in the job queue.
//!
//! A worker thread polls the folder (portable: no OS file events). A file
//! is taken once its size and modification time have stayed the same for
//! [`STABLE_FOR`] (it has finished writing) and it can be opened. Files
//! that finish together go onto one auto-nested sheet ("Nest onto one
//! sheet") or each onto its own ("One sheet per file"); an `.odtf` project
//! is always its own sheet, laid out as saved. The decoding and nesting run
//! on the worker; the app thread only turns the sheet into a queued job.
//!
//! Safety: a hot-folder sheet is only *added* to the queue. It never starts
//! a print: it prints only when the user has started (armed) the queue,
//! through the queue's own gates (`pump_queue`).
//!
//! Processed files move to `Done/`; files that can't be read move to
//! `Failed/` with a `… .txt` note saying why. With moving off, files stay
//! and are remembered (by size and time) so they're taken once; files that
//! were already there when watching started are left alone.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};

use crate::media::Media;
use crate::project::ColorFile;
use crate::{Item, Print, State};

/// A file is ready once unchanged for this long.
pub const STABLE_FOR: Duration = Duration::from_secs(2);
/// How often the folder is looked at.
pub const POLL_EVERY: Duration = Duration::from_secs(1);
/// A ready file waits at most this long for others still being written
/// (files arriving together share a sheet).
pub const BATCH_WAIT: Duration = Duration::from_secs(30);
pub const DONE: &str = "Done";
pub const FAILED: &str = "Failed";
/// The file types taken.
pub const EXTENSIONS: [&str; 10] = [
    "png", "jpg", "jpeg", "tif", "tiff", "pdf", "svg", "zip", "odtf", "webp",
];

/// How files that arrive together are laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    /// Auto-nest them onto one sheet.
    #[default]
    Nest,
    /// One sheet (one queued job) per file.
    PerFile,
}

/// The hot folder settings (saved in the preferences).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotFolder {
    pub on: bool,
    pub folder: Option<PathBuf>,
    pub layout: Layout,
    /// Move processed files to `Done/` and failed ones to `Failed/`.
    pub move_done: bool,
}

impl Default for HotFolder {
    fn default() -> Self {
        Self {
            on: false,
            folder: None,
            layout: Layout::Nest,
            move_done: true,
        }
    }
}

impl HotFolder {
    /// The folder to watch now, if any.
    pub fn watching(&self) -> Option<&Path> {
        self.folder.as_deref().filter(|_| self.on)
    }
}

/// A file the hot folder takes: a supported type, not hidden, not a
/// download or editor temp file.
pub fn is_hot_file(p: &Path) -> bool {
    let Some(name) = p.file_name().map(|n| n.to_string_lossy()) else {
        return false;
    };
    if name.starts_with('.') || name.starts_with("~$") {
        return false;
    }
    p.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|e| EXTENSIONS.contains(&e.as_str()))
}

fn is_project(p: &Path) -> bool {
    p.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(crate::project::EXT))
}

// ── the scanner ───────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq)]
struct Stamp {
    size: u64,
    modified: Option<SystemTime>,
}

#[derive(Debug)]
struct Track {
    stamp: Stamp,
    /// Since when the stamp is unchanged.
    since: Instant,
}

/// Finds the files in one folder that have finished writing.
#[derive(Debug)]
pub struct Scanner {
    pub dir: PathBuf,
    tracks: HashMap<PathBuf, Track>,
    /// Taken already (or there when watching began): never taken again
    /// while they keep this stamp.
    taken: HashSet<(PathBuf, u64, Option<SystemTime>)>,
}

fn stamp_of(p: &Path) -> Option<Stamp> {
    let m = std::fs::metadata(p).ok()?;
    m.is_file().then(|| Stamp {
        size: m.len(),
        modified: m.modified().ok(),
    })
}

impl Scanner {
    /// `skip_existing`: leave the files already in the folder alone.
    pub fn new(dir: &Path, skip_existing: bool) -> Self {
        let mut s = Self {
            dir: dir.to_path_buf(),
            tracks: HashMap::new(),
            taken: HashSet::new(),
        };
        if skip_existing {
            for p in s.candidates() {
                if let Some(st) = stamp_of(&p) {
                    s.taken.insert((p, st.size, st.modified));
                }
            }
        }
        s
    }

    fn candidates(&self) -> Vec<PathBuf> {
        let Ok(rd) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut v: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && is_hot_file(p))
            .collect();
        v.sort();
        v
    }

    /// The files ready at `now`, as one batch: each unchanged for
    /// [`STABLE_FOR`], not empty and openable. While another file is still
    /// being written the batch waits for it (up to [`BATCH_WAIT`]).
    pub fn scan(&mut self, now: Instant) -> Vec<PathBuf> {
        let present = self.candidates();
        self.tracks.retain(|p, _| present.contains(p));
        let mut ready = Vec::new();
        let mut writing = false;
        let mut oldest = Duration::ZERO;
        for p in present {
            let Some(st) = stamp_of(&p) else { continue };
            if self.taken.contains(&(p.clone(), st.size, st.modified)) {
                continue;
            }
            let t = self.tracks.entry(p.clone()).or_insert(Track {
                stamp: st,
                since: now,
            });
            if t.stamp != st {
                t.stamp = st;
                t.since = now;
            }
            let age = now.saturating_duration_since(t.since);
            if st.size == 0 {
                continue;
            }
            if age >= STABLE_FOR && std::fs::File::open(&p).is_ok() {
                oldest = oldest.max(age);
                ready.push(p);
            } else {
                writing = true;
            }
        }
        if ready.is_empty() || (writing && oldest < BATCH_WAIT) {
            return Vec::new();
        }
        for p in &ready {
            if let Some(t) = self.tracks.remove(p) {
                self.taken
                    .insert((p.clone(), t.stamp.size, t.stamp.modified));
            }
        }
        ready
    }
}

/// Files of one batch → the sheets to make: `.odtf` projects alone, the
/// rest together (nest) or one by one.
pub fn group(files: Vec<PathBuf>, layout: Layout) -> Vec<Vec<PathBuf>> {
    let (projects, art): (Vec<_>, Vec<_>) = files.into_iter().partition(|p| is_project(p));
    let mut out: Vec<Vec<PathBuf>> = projects.into_iter().map(|p| vec![p]).collect();
    match layout {
        Layout::Nest if !art.is_empty() => out.push(art),
        Layout::Nest => {}
        Layout::PerFile => out.extend(art.into_iter().map(|p| vec![p])),
    }
    out
}

// ── moving files ──────────────────────────────────────────────────────

/// `dir/name`, or `dir/name (2).ext`, … when that's taken.
pub fn free_name(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    (2..10_000)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

/// Move `p` into `<its folder>/<sub>/`; the new path.
pub fn move_into(p: &Path, sub: &str) -> Result<PathBuf, String> {
    let dir = p.parent().ok_or_else(|| "no folder".to_string())?.join(sub);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let to = free_name(&dir, &name);
    std::fs::rename(p, &to)
        .or_else(|_| std::fs::copy(p, &to).and_then(|_| std::fs::remove_file(p)))
        .map_err(|e| e.to_string())?;
    Ok(to)
}

/// Move a file that couldn't be imported to `Failed/` with a note.
pub fn fail(p: &Path, why: &str) -> Option<PathBuf> {
    let to = move_into(p, FAILED).ok()?;
    let name = to
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let note = to.with_file_name(format!("{name}.txt"));
    let _ = std::fs::write(
        &note,
        format!(
            "OpenDTF couldn't add {name} to the queue.\n\n{why}\n\nFix the file and save it \
             into the hot folder again.\n"
        ),
    );
    Some(to)
}

// ── building a sheet (on the worker) ──────────────────────────────────

/// What the worker needs to lay a sheet out: the new-sheet defaults and
/// the Auto-nest settings.
#[derive(Debug, Clone)]
pub struct Config {
    pub hot: HotFolder,
    pub media: Media,
    pub spacing_mm: f32,
    pub print: Print,
    pub gang: (crate::gang::Mode, crate::gang::Turns, crate::gang::Order),
    /// Where ZIP archives are extracted.
    pub imports: PathBuf,
}

/// A sheet made from hot-folder files, ready to be queued.
pub struct Sheet {
    pub items: Vec<Item>,
    /// Embedded ICC profiles, by item index.
    pub icc: Vec<(usize, Vec<u8>)>,
    pub media: Media,
    pub spacing_mm: f32,
    pub print: Print,
    /// The project's color choices (`.odtf` only; else the app's).
    pub color: Option<ColorFile>,
    pub name: String,
    pub notes: Vec<String>,
}

/// One batch's outcome, sent to the app thread.
pub struct Built {
    /// The files (where they are now: `Done/`, `Failed/` or unmoved).
    pub files: usize,
    pub sheet: Result<Sheet, String>,
}

fn stem(p: &Path) -> String {
    p.file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Hot folder".into())
}

fn name_for(files: &[PathBuf]) -> String {
    match files {
        [one] => stem(one),
        [first, rest @ ..] => format!("{} + {} more", stem(first), rest.len()),
        [] => "Hot folder".into(),
    }
}

/// A scratch sheet with the config's defaults (never the user's sheet).
fn scratch(cfg: &Config) -> State {
    let mut t = State {
        media: cfg.media,
        spacing_mm: cfg.spacing_mm,
        print: cfg.print,
        ..State::default()
    };
    // The printable width (film guard and reach), as the canvas has it.
    t.refresh_roll();
    (t.gang.mode, t.gang.turns, t.gang.order) = cfg.gang;
    t
}

/// Decode and lay out `files` as one sheet.
pub fn build(files: &[PathBuf], cfg: &Config) -> Result<Sheet, String> {
    if let [p] = files
        && is_project(p)
    {
        let f = crate::project::read(p)?;
        let (media, spacing_mm, print, color) = (
            f.sheet.media,
            f.sheet.spacing_mm,
            f.sheet.print,
            f.sheet.color.clone(),
        );
        let t = crate::project::scratch_state_in(f, p.parent())?;
        if t.items.is_empty() {
            return Err("The project has no artwork.".into());
        }
        return Ok(Sheet {
            items: t.items,
            icc: Vec::new(),
            media,
            spacing_mm,
            print,
            color: Some(color),
            name: stem(p),
            notes: Vec::new(),
        });
    }
    let mut t = scratch(cfg);
    let batch = crate::import::expand(files, &cfg.imports);
    let mut icc = Vec::new();
    let mut err = None;
    for e in &batch.entries {
        match crate::importer::load_entry_guarded(e, t.roll_mm) {
            Ok((it, profile)) => {
                for _ in 0..e.qty.max(1) {
                    let mut it = it.clone();
                    it.w_mm = it.w_mm.clamp(5.0, t.roll_mm.max(5.0));
                    t.items.push(it);
                }
                if let Some(p) = profile {
                    icc.push((t.items.len() - 1, p));
                }
            }
            Err(m) => err = Some(m),
        }
    }
    if t.items.is_empty() {
        return Err(err
            .or_else(|| batch.notes.first().cloned())
            .unwrap_or_else(|| "No supported artwork in it.".into()));
    }
    t.lay_out_new(0);
    let mut notes = batch.notes;
    notes.extend(err);
    Ok(Sheet {
        items: t.items,
        icc,
        media: t.media,
        spacing_mm: t.spacing_mm,
        print: t.print,
        color: None,
        name: name_for(files),
        notes,
    })
}

/// Build one group and move its files (`Done/` or `Failed/`). Items keep
/// pointing at their files' new places.
pub fn process(files: &[PathBuf], cfg: &Config) -> Built {
    // A crash while reading a file fails that sheet, not the watcher.
    let mut sheet = crate::safety::catching(|| build(files, cfg))
        .unwrap_or_else(|m| Err(format!("The file couldn't be read ({m}).")));
    if cfg.hot.move_done {
        match &mut sheet {
            Ok(sh) => {
                for f in files {
                    if let Ok(to) = move_into(f, DONE) {
                        for it in &mut sh.items {
                            if it.path.as_deref() == Some(f.as_path()) {
                                it.path = Some(to.clone());
                            }
                        }
                    }
                }
            }
            Err(why) => {
                for f in files {
                    fail(f, why);
                }
            }
        }
    }
    Built {
        files: files.len(),
        sheet,
    }
}

// ── the worker ────────────────────────────────────────────────────────

/// The app side of the watcher: the config it reads, the results it sends.
pub struct Watcher {
    pub config: Arc<Mutex<Option<Config>>>,
    pub results: Receiver<Built>,
}

/// Start the watcher thread. It looks at the config every
/// [`POLL_EVERY`]; `None` (or the hot folder off) leaves it idle.
pub fn spawn(wake: Option<rune::Waker>) -> Watcher {
    let config: Arc<Mutex<Option<Config>>> = Arc::new(Mutex::new(None));
    let (tx, results) = channel();
    let cfg = config.clone();
    let _ = std::thread::Builder::new()
        .name("opendtf-hot-folder".into())
        .spawn(move || run(cfg, tx, wake));
    Watcher { config, results }
}

fn run(config: Arc<Mutex<Option<Config>>>, tx: Sender<Built>, wake: Option<rune::Waker>) {
    let mut scanner: Option<Scanner> = None;
    loop {
        std::thread::sleep(POLL_EVERY);
        let Ok(cfg) = config.lock().map(|c| c.clone()) else {
            return;
        };
        let Some(cfg) = cfg else {
            scanner = None;
            continue;
        };
        let Some(dir) = cfg.hot.watching().map(Path::to_path_buf) else {
            scanner = None;
            continue;
        };
        if scanner.as_ref().is_none_or(|s| s.dir != dir) {
            // With moving off, what's already there stays put.
            scanner = Some(Scanner::new(&dir, !cfg.hot.move_done));
            crate::support::info("hot folder: watching");
        }
        let Some(sc) = scanner.as_mut() else { continue };
        let ready = sc.scan(Instant::now());
        for g in group(ready, cfg.hot.layout) {
            let built = process(&g, &cfg);
            if tx.send(built).is_err() {
                return;
            }
            if let Some(w) = &wake {
                w();
            }
        }
    }
}

// ── the app side ──────────────────────────────────────────────────────

impl State {
    /// The config the watcher works with: the hot folder settings and the
    /// new-sheet defaults.
    fn hot_config(&self) -> Config {
        let p = &self.prefs.prefs;
        let mut print = self.print;
        print.margin_mm = p.margin_mm;
        print.speed = p.print_speed;
        let mut hot = p.hot_folder.clone();
        // Design only: the hot folder (it fills the print queue) rests.
        hot.on &= p.printer_tools;
        Config {
            hot,
            media: p.media,
            spacing_mm: p.gap_mm,
            print,
            gang: (self.gang.mode, self.gang.turns, self.gang.order),
            imports: crate::project::settings_dir()
                .map(|d| d.join("imports"))
                .unwrap_or_else(|| std::env::temp_dir().join("opendtf-imports")),
        }
    }

    /// From the poll: keep the watcher's config current (starting it the
    /// first time the hot folder is on) and queue what it made.
    pub fn poll_hot_folder(&mut self) -> bool {
        if crate::headless() {
            return false;
        }
        if self.hot.is_none()
            && self.printer_tools()
            && self.prefs.prefs.hot_folder.watching().is_some()
        {
            self.hot = Some(spawn(self.waker.clone()));
        }
        let Some(w) = &self.hot else { return false };
        let cfg = self.hot_config();
        if let Ok(mut c) = w.config.lock() {
            *c = Some(cfg);
        }
        let done: Vec<Built> = w.results.try_iter().collect();
        let changed = !done.is_empty();
        for b in done {
            self.queue_hot_sheet(b);
        }
        changed
    }

    /// Turn a hot-folder sheet into a queued job. Never starts printing:
    /// the queue prints it only when the user has started the queue.
    pub fn queue_hot_sheet(&mut self, b: Built) {
        let sh = match b.sheet {
            Ok(sh) => sh,
            Err(e) => {
                crate::support::warn(format!("hot folder: a file couldn't be added: {e}"));
                self.message = Some(format!(
                    "Hot folder: {e}{}",
                    if self.prefs.prefs.hot_folder.move_done {
                        " (moved to “Failed”)"
                    } else {
                        ""
                    }
                ));
                return;
            }
        };
        let mut t = State {
            media: sh.media,
            spacing_mm: sh.spacing_mm,
            print: sh.print,
            ..State::default()
        };
        t.prices = self.prices.clone();
        t.prefs.prefs = self.prefs.prefs.clone();
        // This printer's printable width for the sheet.
        t.refresh_roll();
        sh.color
            .clone()
            .unwrap_or_else(|| ColorFile::of(&self.color))
            .apply(&mut t.color);
        t.items = sh.items;
        for (i, p) in sh.icc {
            if let Some(it) = t.items.get(i) {
                let source = it.source.clone();
                t.color.register_embedded(&source, Some(p));
            }
        }
        if let Some(msg) = t.fit_problem() {
            crate::support::warn("hot folder: a sheet doesn't fit the film");
            self.message = Some(format!("Hot folder: “{}” wasn't queued. {msg}", sh.name));
            return;
        }
        // The job takes the queue's ids and folder.
        std::mem::swap(&mut t.jobs, &mut self.jobs);
        let mut job = t.snapshot_job();
        std::mem::swap(&mut t.jobs, &mut self.jobs);
        job.info.name = sh.name.clone();
        let n = self.jobs.push(job);
        let total = self.jobs.jobs.len();
        crate::support::info(format!(
            "hot folder: queued a sheet from {} file{} (job {n} of {total})",
            b.files,
            if b.files == 1 { "" } else { "s" }
        ));
        let mut note = format!(
            "Hot folder: “{}” added to the queue: job {n} of {total}.",
            sh.name
        );
        if !self.jobs.armed && self.jobs.active.is_none() {
            note += " Start the queue to print.";
        }
        if let Some(extra) = sh.notes.first() {
            note += &format!(" {extra}");
        }
        self.toast(note);
        self.jobs.save();
    }

    /// Settings → Hot folder → Choose…
    pub fn choose_hot_folder(&mut self, tx: &mut rune::Tx) {
        let options = rune::FileDialogOptions {
            title: "Choose the hot folder".into(),
            directory: self.prefs.prefs.hot_folder.folder.clone(),
            ..Default::default()
        };
        tx.open_folder(options, |s: &mut State, result, _| match result {
            Ok(Some(dir)) => s.set_prefs(|p| {
                p.hot_folder.folder = Some(dir);
                p.hot_folder.on = true;
            }),
            Ok(None) => {}
            Err(e) => s.message = Some(format!("Folder dialog failed: {e}")),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("opendtf-hot-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn png(p: &Path, w: u32, h: u32) {
        image::RgbaImage::from_pixel(w, h, image::Rgba([200, 30, 30, 255]))
            .save(p)
            .unwrap();
    }

    fn cfg(dir: &Path, layout: Layout, move_done: bool) -> Config {
        let s = State::default();
        Config {
            hot: HotFolder {
                on: true,
                folder: Some(dir.to_path_buf()),
                layout,
                move_done,
            },
            media: s.media,
            spacing_mm: 5.0,
            print: s.print,
            gang: (s.gang.mode, s.gang.turns, s.gang.order),
            imports: dir.join(".imports"),
        }
    }

    #[test]
    fn only_artwork_and_projects_are_taken() {
        for ok in [
            "a.png", "B.JPG", "c.tiff", "d.pdf", "e.svg", "f.zip", "g.odtf", "h.jpeg",
        ] {
            assert!(is_hot_file(Path::new(ok)), "{ok}");
        }
        for no in [
            ".a.png",
            "~$x.png",
            "a.crdownload",
            "a.part",
            "a.txt",
            "noext",
        ] {
            assert!(!is_hot_file(Path::new(no)), "{no}");
        }
    }

    #[test]
    fn a_file_is_taken_once_it_stops_changing() {
        let d = temp("stable");
        let t0 = Instant::now();
        let mut sc = Scanner::new(&d, false);
        let p = d.join("logo.png");
        std::fs::write(&p, b"partial").unwrap();
        assert!(sc.scan(t0).is_empty(), "just appeared");
        assert!(sc.scan(t0 + Duration::from_secs(1)).is_empty());
        // Still being written: the clock starts again.
        std::fs::write(&p, b"partial, more bytes").unwrap();
        assert!(sc.scan(t0 + Duration::from_millis(2500)).is_empty());
        assert!(sc.scan(t0 + Duration::from_millis(4000)).is_empty());
        assert_eq!(sc.scan(t0 + Duration::from_millis(4600)), vec![p.clone()]);
        // Taken once.
        assert!(sc.scan(t0 + Duration::from_secs(10)).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn files_written_together_wait_for_each_other() {
        let d = temp("batch");
        let t0 = Instant::now();
        let mut sc = Scanner::new(&d, false);
        let (a, b) = (d.join("a.png"), d.join("b.png"));
        std::fs::write(&a, b"aaaa").unwrap();
        sc.scan(t0);
        std::fs::write(&b, b"bb").unwrap();
        sc.scan(t0 + Duration::from_secs(1));
        // a is ready, b still settling: nothing yet.
        assert!(sc.scan(t0 + Duration::from_millis(2100)).is_empty());
        assert_eq!(sc.scan(t0 + Duration::from_millis(3100)), vec![a, b]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn empty_hidden_and_existing_files_are_left_alone() {
        let d = temp("skip");
        let old = d.join("old.png");
        std::fs::write(&old, b"already here").unwrap();
        let mut sc = Scanner::new(&d, true);
        std::fs::write(d.join("empty.png"), b"").unwrap();
        std::fs::write(d.join(".hidden.png"), b"x").unwrap();
        std::fs::write(d.join("notes.txt"), b"x").unwrap();
        std::fs::create_dir_all(d.join(DONE)).unwrap();
        std::fs::write(d.join(DONE).join("done.png"), b"x").unwrap();
        let t0 = Instant::now();
        sc.scan(t0);
        assert!(sc.scan(t0 + Duration::from_secs(5)).is_empty());
        // A changed old file is new work.
        std::fs::write(&old, b"saved again, longer").unwrap();
        sc.scan(t0 + Duration::from_secs(6));
        assert_eq!(sc.scan(t0 + Duration::from_secs(9)), vec![old]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn projects_get_their_own_sheet() {
        let f = |n: &str| PathBuf::from(n);
        let files = vec![f("a.png"), f("b.odtf"), f("c.pdf")];
        assert_eq!(
            group(files.clone(), Layout::Nest),
            vec![vec![f("b.odtf")], vec![f("a.png"), f("c.pdf")]]
        );
        assert_eq!(
            group(files, Layout::PerFile),
            vec![vec![f("b.odtf")], vec![f("a.png")], vec![f("c.pdf")]]
        );
        assert!(group(vec![], Layout::Nest).is_empty());
    }

    #[test]
    fn names_never_overwrite() {
        let d = temp("names");
        std::fs::write(d.join("a.png"), b"1").unwrap();
        std::fs::write(d.join("a (2).png"), b"2").unwrap();
        assert_eq!(free_name(&d, "a.png"), d.join("a (3).png"));
        assert_eq!(free_name(&d, "b.png"), d.join("b.png"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn nested_files_become_one_sheet_and_move_to_done() {
        let d = temp("nest");
        let (a, b) = (d.join("Logo.png"), d.join("Badge.png"));
        png(&a, 300, 300);
        png(&b, 600, 150);
        let built = process(&[a.clone(), b.clone()], &cfg(&d, Layout::Nest, true));
        let sh = built.sheet.expect("built");
        assert_eq!(sh.items.len(), 2);
        assert_eq!(sh.name, "Logo + 1 more");
        // Laid out side by side or stacked, never on top of each other.
        let (i, j) = (&sh.items[0], &sh.items[1]);
        let apart = i.x_mm + i.w_mm <= j.x_mm + 0.01
            || j.x_mm + j.w_mm <= i.x_mm + 0.01
            || i.y_mm + i.h_mm() <= j.y_mm + 0.01
            || j.y_mm + j.h_mm() <= i.y_mm + 0.01;
        assert!(apart, "overlap");
        assert!(!a.exists() && !b.exists());
        assert!(d.join(DONE).join("Logo.png").exists());
        assert!(sh.items.iter().all(|it| {
            it.path
                .as_ref()
                .is_some_and(|p| p.starts_with(d.join(DONE)))
        }));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_broken_file_goes_to_failed_with_a_note() {
        let d = temp("fail");
        let bad = d.join("broken.png");
        std::fs::write(&bad, b"not a png").unwrap();
        let built = process(std::slice::from_ref(&bad), &cfg(&d, Layout::PerFile, true));
        assert!(built.sheet.is_err());
        assert!(!bad.exists());
        assert!(d.join(FAILED).join("broken.png").exists());
        let note = std::fs::read_to_string(d.join(FAILED).join("broken.png.txt")).unwrap();
        assert!(note.contains("couldn't add broken.png"), "{note}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn without_moving_files_stay_put() {
        let d = temp("stay");
        let a = d.join("a.png");
        png(&a, 100, 100);
        let built = process(std::slice::from_ref(&a), &cfg(&d, Layout::PerFile, false));
        assert!(built.sheet.is_ok());
        assert!(a.exists());
        assert!(!d.join(DONE).exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A hot-folder sheet joins the queue and leaves the user's sheet and
    /// the queue's armed state alone: it never starts a print by itself.
    #[test]
    fn queued_sheets_never_start_the_queue() {
        let d = temp("queue");
        let a = d.join("Shirt front.png");
        png(&a, 300, 300);
        let mut s = State::default();
        let before = s.items.len();
        let built = process(&[a], &cfg(&d, Layout::PerFile, true));
        s.queue_hot_sheet(built);
        assert_eq!(s.jobs.jobs.len(), 1);
        assert_eq!(s.jobs.jobs[0].info.name, "Shirt front");
        assert!(!s.jobs.armed, "not started");
        assert!(s.jobs.active.is_none());
        assert_eq!(s.items.len(), before, "the user's sheet is untouched");
        // Nothing starts while the queue isn't armed, printer or not.
        assert!(matches!(s.jobs.next(true), crate::queue::Next::Nothing));
        // An armed queue takes it in turn.
        s.jobs.start();
        assert!(matches!(s.jobs.next(true), crate::queue::Next::Start(_)));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn hot_folder_settings_default_off() {
        let h = HotFolder::default();
        assert!(!h.on && h.folder.is_none() && h.move_done);
        assert!(h.watching().is_none());
        let h = HotFolder {
            on: true,
            folder: Some("/x".into()),
            ..h
        };
        assert_eq!(h.watching(), Some(Path::new("/x")));
        // Older preference files have no hot folder: off.
        let p: crate::prefs::Prefs = serde_json::from_str("{}").unwrap();
        assert!(!p.hot_folder.on);
    }
}
