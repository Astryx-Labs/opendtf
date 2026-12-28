//! Adding artwork and opening projects without freezing the window.
//!
//! Decoding a photo, making its display proxy, histogram and thumbnail
//! takes a few hundred milliseconds on a small laptop; a batch of twenty
//! took the UI thread for seconds. Here the expensive part runs on worker
//! threads (a few files at once) and builds finished [`Item`]s; the poll
//! installs each batch when all of it is ready, in the order it was asked
//! for, as one undo step. The status line shows the progress meanwhile.
//!
//! Headless renders and tests (unless they ask for the real path) do it all
//! on the calling thread, as before.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
#[cfg(test)]
use std::time::Instant;

use crate::{Artwork, Item, State, import, load_artwork, project, tools};

/// Worker threads decoding at once (at most).
const THREADS: usize = 4;
/// The status line's progress is redrawn at most this often.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

thread_local! {
    /// Tests: use the worker threads, as the app does.
    pub static IMPORT_ASYNC_IN_TESTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Import on the calling thread: headless renders, and tests (unless they
/// ask for the real, off-thread path).
fn sync_imports() -> bool {
    crate::headless() || (cfg!(test) && !IMPORT_ASYNC_IN_TESTS.with(|c| c.get()))
}

/// Files done of all found, shared with the workers.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicUsize,
    pub total: AtomicUsize,
}

/// One artwork of a batch, ready to place.
pub struct Ready {
    pub item: Item,
    /// The file's embedded ICC profile.
    pub icc: Option<Vec<u8>>,
    /// Copies to add.
    pub qty: u32,
}

/// A batch of artwork, decoded and prepared.
pub struct Prepared {
    pub label: String,
    pub notes: Vec<String>,
    pub is_batch: bool,
    /// In batch order; an error says which file couldn't be opened.
    pub entries: Vec<Result<Ready, String>>,
}

enum Done {
    Artwork(Prepared),
    Project(PathBuf, Result<Box<project::Opened>, String>),
}

struct Pending {
    rx: mpsc::Receiver<Done>,
    progress: Arc<Progress>,
    /// "Adding artwork" / "Opening Order 1043".
    what: String,
}

/// Imports and project opens running on workers, oldest first.
#[derive(Default)]
pub struct Imports {
    pending: VecDeque<Pending>,
    /// The progress the status line last showed, and its text.
    shown: Option<(usize, usize)>,
    line: Option<String>,
}

/// `f` over `items` on up to [`THREADS`] threads; results in order.
pub fn par_map<T: Sync, R: Send>(
    items: &[T],
    f: impl Fn(&T) -> R + Sync,
    progress: &Progress,
) -> Vec<R> {
    let threads = std::thread::available_parallelism()
        .map_or(2, |n| n.get())
        .min(THREADS)
        .min(items.len());
    if threads <= 1 {
        return items
            .iter()
            .map(|t| {
                let r = f(t);
                progress.done.fetch_add(1, Ordering::Relaxed);
                r
            })
            .collect();
    }
    let next = AtomicUsize::new(0);
    let out: Vec<Mutex<Option<R>>> = items.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|sc| {
        for _ in 0..threads {
            sc.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(t) = items.get(i) else { break };
                    let r = f(t);
                    *out[i].lock().unwrap_or_else(|p| p.into_inner()) = Some(r);
                    progress.done.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
    });
    out.into_iter()
        .map(|m| {
            m.into_inner()
                .unwrap_or_else(|p| p.into_inner())
                .expect("every item mapped")
        })
        .collect()
}

/// Expand `paths` (folders, ZIP archives, PDF pages) and load every artwork.
pub fn prepare(paths: &[PathBuf], roll_mm: f32, progress: &Progress) -> Prepared {
    let root = import::imports_root();
    // A file that crashes a decoder is reported, never fatal.
    let batch = crate::safety::catching(|| import::expand(paths, &root)).unwrap_or_else(|m| {
        import::Batch {
            notes: vec![format!("Couldn't read what was added: {m}")],
            ..Default::default()
        }
    });
    progress.total.store(batch.entries.len(), Ordering::Relaxed);
    let entries = par_map(
        &batch.entries,
        |e| {
            load_entry_guarded(e, roll_mm).map(|(item, icc)| Ready {
                item,
                icc,
                qty: e.qty,
            })
        },
        progress,
    );
    Prepared {
        label: batch.label,
        notes: batch.notes,
        is_batch: batch.is_batch,
        entries,
    }
}

/// [`load_entry`], with a decoder crash turned into an error for that file.
pub fn load_entry_guarded(
    e: &import::Entry,
    roll_mm: f32,
) -> Result<(Item, Option<Vec<u8>>), String> {
    crate::safety::catching(|| load_entry(e, roll_mm)).unwrap_or_else(|m| {
        Err(format!(
            "Couldn't open {}: the file is damaged or not supported ({m}).",
            e.path.display()
        ))
    })
}

/// One artwork of a batch, with the ICC profile its file carried.
pub fn load_entry(e: &import::Entry, roll_mm: f32) -> Result<(Item, Option<Vec<u8>>), String> {
    let open = |m: String| format!("Couldn't open {}: {m}", e.path.display());
    match opendtf_rip::vector::VectorArt::open_page(&e.path, e.page.unwrap_or(0)) {
        // SVG / PDF: keep the vector, rasterize at the print size.
        Ok(Some(v)) => {
            let mut it = tools::vector_item(v, roll_mm).map_err(open)?;
            it.name = e.name.clone();
            it.path = Some(e.path.clone());
            return Ok((it, None));
        }
        Ok(None) => {}
        Err(m) => return Err(open(m)),
    }
    let Artwork { image, spot, icc } = load_artwork(&e.path)?;
    let w_mm = import_width_mm(image.width(), crate::ppi::file_ppi(&e.path));
    let mut it = Item::new(e.name.clone(), image, w_mm);
    it.spot = spot;
    it.path = Some(e.path.clone());
    Ok((it, icc))
}

/// The width a raster artwork comes in at: its file's own resolution when it
/// has a usable one ([`crate::ppi`]), else 300 ppi rounded to the millimeter
/// as before.
pub fn import_width_mm(width_px: u32, file_ppi: Option<f32>) -> f32 {
    match file_ppi {
        Some(ppi) => width_px as f32 / ppi * 25.4,
        None => (width_px as f32 / 300.0 * 25.4).round(),
    }
}

/// Run `work` on a worker; its answer lands in the poll (in request order).
fn spawn(s: &mut State, what: String, work: impl FnOnce(&Progress) -> Done + Send + 'static) {
    let (tx, rx) = mpsc::channel();
    let progress = Arc::new(Progress::default());
    let p = progress.clone();
    let wake = s.waker.clone();
    let started = std::thread::Builder::new()
        .name("opendtf-import".into())
        .spawn(move || {
            // Redraw the progress now and then while the files load.
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let ticker = wake.clone().map(|w| {
                let (stop, p) = (stop.clone(), p.clone());
                std::thread::spawn(move || {
                    let mut seen = 0;
                    while !stop.load(Ordering::Relaxed) {
                        std::thread::sleep(PROGRESS_EVERY);
                        let now = p.done.load(Ordering::Relaxed);
                        if now != seen && !stop.load(Ordering::Relaxed) {
                            seen = now;
                            w();
                        }
                    }
                })
            });
            let done = work(&p);
            stop.store(true, Ordering::Relaxed);
            let _ = tx.send(done);
            if let Some(w) = &wake {
                w();
            }
            if let Some(t) = ticker {
                let _ = t.join();
            }
        });
    if started.is_err() {
        s.message = Some("Couldn't start loading: the system has no thread to spare.".into());
        return;
    }
    s.imports.pending.push_back(Pending { rx, progress, what });
}

impl State {
    /// Add artwork: files, folders, ZIP archives and multipage PDFs, each
    /// file as many times as its name asks ("Logo 6 copies.png"). A batch
    /// (a folder, an archive, several files or pages) is laid out below what
    /// is already on the sheet. One undo step. Loads on workers; the items
    /// appear when the whole batch is ready.
    pub fn add(&mut self, paths: &[PathBuf]) {
        let roll_mm = self.roll_mm;
        if sync_imports() {
            let b = prepare(paths, roll_mm, &Progress::default());
            self.install_batch(b);
            return;
        }
        let paths = paths.to_vec();
        spawn(self, "Adding artwork".into(), move |p| {
            Done::Artwork(prepare(&paths, roll_mm, p))
        });
        self.imports.shown = None;
        self.poll_imports();
    }

    /// File → Open (a path): load it, make it the project, remember it. The
    /// images load on workers; the sheet is replaced when they're ready.
    pub fn open_project(&mut self, path: &Path) {
        if sync_imports() {
            let r = project::read(path)
                .map(|f| project::prepare_project(f, path.parent(), &Progress::default()));
            self.finish_open(path, r);
            return;
        }
        let path = path.to_path_buf();
        let what = format!(
            "Opening {}",
            path.file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        );
        spawn(self, what, move |p| {
            let r = project::read(&path)
                .map(|f| Box::new(project::prepare_project(f, path.parent(), p)));
            Done::Project(path, r)
        });
        self.imports.shown = None;
        self.poll_imports();
    }

    /// Install finished imports (in the order they were asked for) and keep
    /// the status line's progress current. True when something changed.
    pub fn poll_imports(&mut self) -> bool {
        let mut changed = false;
        while let Some(front) = self.imports.pending.front() {
            match front.rx.try_recv() {
                Ok(done) => {
                    self.imports.pending.pop_front();
                    self.imports.shown = None;
                    // The progress line is done with.
                    if self.message.is_some() && self.message == self.imports.line {
                        self.message = None;
                    }
                    match done {
                        Done::Artwork(b) => self.install_batch(b),
                        Done::Project(path, r) => self.finish_open(&path, r.map(|o| *o)),
                    }
                    changed = true;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    let what = self.imports.pending.pop_front().map(|p| p.what);
                    self.imports.shown = None;
                    self.message = Some(format!(
                        "{} failed: a file couldn't be read.",
                        what.unwrap_or_default()
                    ));
                    changed = true;
                }
            }
        }
        if let Some(p) = self.imports.pending.front() {
            let now = (
                p.progress.done.load(Ordering::Relaxed),
                p.progress.total.load(Ordering::Relaxed),
            );
            if self.imports.shown != Some(now) {
                self.imports.shown = Some(now);
                let more = self.imports.pending.len() - 1;
                self.message = Some(
                    match now {
                        (_, 0) => format!("{}…", p.what),
                        (d, t) => format!("{}: {d} of {t}…", p.what),
                    } + &if more > 0 {
                        format!(" ({more} more waiting)")
                    } else {
                        String::new()
                    },
                );
                self.imports.line = self.message.clone();
                changed = true;
            }
        }
        changed
    }

    /// Put a prepared batch on the sheet (one undo step).
    pub fn install_batch(&mut self, batch: Prepared) {
        let before = self.items.len();
        let mut first = true;
        let mut err = None;
        for e in batch.entries {
            let Ready { item, icc, qty } = match e {
                Ok(r) => r,
                Err(m) => {
                    err = Some(m);
                    continue;
                }
            };
            if first {
                self.checkpoint();
                first = false;
            }
            for _ in 0..qty.max(1) {
                self.push_item(item.clone());
            }
            // Embedded profile is keyed to the untouched source image (shared
            // by the copies), so edits (which make a new working image) keep it.
            if icc.is_some() {
                let source = self.items[self.items.len() - 1].source.clone();
                self.color.register_embedded(&source, icc);
            }
        }
        let added = self.items.len() - before;
        if added == 0 {
            self.message = err
                .or_else(|| batch.notes.first().cloned())
                .or_else(|| Some("Nothing to add there: no supported artwork.".into()));
            return;
        }
        if batch.is_batch || added > 1 {
            self.lay_out_new(before);
        }
        self.select(Some(self.items.len() - 1));
        if batch.is_batch || added > 1 {
            let mut m = format!(
                "Added {added} item{} from \u{2018}{}\u{2019}.",
                if added == 1 { "" } else { "s" },
                batch.label
            );
            if let Some(n) = batch.notes.first().or(err.as_ref()) {
                m += &format!(" {n}");
            }
            self.message = Some(m);
        } else if let Some(n) = batch.notes.first().or(err.as_ref()) {
            self.message = Some(n.clone());
        }
    }
}

/// Tests: run the poll until every import landed.
#[cfg(test)]
pub fn settle(s: &mut State) {
    let t = Instant::now();
    while !s.imports.pending.is_empty() {
        assert!(
            t.elapsed() < Duration::from_secs(60),
            "imports never finished"
        );
        s.poll_imports();
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(dir: &Path, name: &str, w: u32, shade: u8) -> PathBuf {
        let p = dir.join(name);
        image::RgbaImage::from_fn(w, w / 2 + 1, |x, _| image::Rgba([shade, x as u8, 9, 255]))
            .save(&p)
            .unwrap();
        p
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("opendtf-importer-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn batches_load_off_the_ui_thread_and_land_in_order_as_one_step() {
        IMPORT_ASYNC_IN_TESTS.with(|c| c.set(true));
        let d = temp_dir("order");
        let first: Vec<PathBuf> = (0..6)
            .map(|k| png(&d, &format!("a{k}.png"), 40 + 30 * (5 - k), k as u8))
            .collect();
        let second = vec![png(&d, "b.png", 30, 99)];
        let mut s = State::default();
        s.add(&first);
        // Checked right after the first add: the second add polls, so on a
        // slow CI runner the first batch may already have landed by then.
        assert!(s.items.is_empty(), "nothing placed until it's ready");
        s.add(&second);
        assert!(
            s.message
                .as_deref()
                .is_some_and(|m| m.starts_with("Adding artwork"))
        );
        settle(&mut s);
        IMPORT_ASYNC_IN_TESTS.with(|c| c.set(false));
        let names: Vec<&str> = s.items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "a0.png", "a1.png", "a2.png", "a3.png", "a4.png", "a5.png", "b.png"
            ]
        );
        // Each batch is one undo step.
        assert!(s.undo());
        assert_eq!(s.items.len(), 6);
        assert!(s.undo());
        assert!(s.items.is_empty());
    }

    #[test]
    fn the_same_batch_gives_the_same_sheet_either_way() {
        let d = temp_dir("same");
        let files: Vec<PathBuf> = (0..5)
            .map(|k| png(&d, &format!("p{k} 2 copies.png"), 50 + 17 * k, k as u8))
            .collect();
        let mut a = State::default();
        a.add(&files);
        IMPORT_ASYNC_IN_TESTS.with(|c| c.set(true));
        let mut b = State::default();
        b.add(&files);
        settle(&mut b);
        IMPORT_ASYNC_IN_TESTS.with(|c| c.set(false));
        let layout = |s: &State| -> Vec<(String, [u32; 4], (u32, u32))> {
            s.items
                .iter()
                .map(|i| {
                    (
                        i.name.clone(),
                        [i.x_mm, i.y_mm, i.w_mm, i.h_mm()].map(f32::to_bits),
                        i.source.dimensions(),
                    )
                })
                .collect()
        };
        assert_eq!(a.items.len(), 10);
        assert_eq!(layout(&a), layout(&b));
        assert_eq!(a.message, b.message);
    }

    #[test]
    fn a_project_opens_on_workers_and_is_clean() {
        let d = temp_dir("project");
        let mut s = State::default();
        s.add(&[png(&d, "one.png", 80, 1), png(&d, "two.png", 60, 2)]);
        crate::scenes::render_all_now(&mut s);
        let path = d.join("job.odtf");
        s.save_project_to(&path).unwrap();
        IMPORT_ASYNC_IN_TESTS.with(|c| c.set(true));
        let mut t = State::default();
        t.open_project(&path);
        // A tiny project can finish on its worker before open_project's own
        // poll, so it may already be installed here; either way it settles.
        settle(&mut t);
        IMPORT_ASYNC_IN_TESTS.with(|c| c.set(false));
        assert_eq!(t.items.len(), 2);
        assert_eq!(t.project.path.as_deref(), Some(path.as_path()));
        assert!(!t.is_dirty());
        assert_eq!(t.message.as_deref(), Some("Opened job.odtf."));
    }
}
