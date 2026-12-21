//! UI-thread performance: tests for the off-thread and capped work, and
//! benchmarks on real art (ignored; run by hand):
//!
//! ```text
//! OPENDTF_SCENE_ART=<folder of test photos> \
//!   cargo test -p opendtf-app --release perf_bench_ -- --ignored --nocapture --test-threads 1
//! ```

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::{State, scenes};

fn art() -> Vec<PathBuf> {
    let Some(root) = std::env::var_os("OPENDTF_SCENE_ART") else {
        return Vec::new();
    };
    let mut v = Vec::new();
    for shot in [
        "workspace",
        "editing",
        "white",
        "background-removal",
        "gang-sheet",
    ] {
        v.extend(scenes::scene_art(shot));
    }
    let _ = root;
    v
}

fn per_call(n: u32, mut f: impl FnMut()) -> Duration {
    let t = Instant::now();
    for _ in 0..n {
        f();
    }
    t.elapsed() / n
}

#[test]
#[ignore]
fn perf_bench_import() {
    let paths = art();
    if paths.is_empty() {
        eprintln!("OPENDTF_SCENE_ART not set");
        return;
    }
    let mut s = State::default();
    crate::importer::IMPORT_ASYNC_IN_TESTS.with(|c| c.set(true));
    let t = Instant::now();
    s.add(&paths);
    // The UI thread's share: the request, then each poll (the install).
    let mut ui = t.elapsed();
    let mut worst = ui;
    while s.items.is_empty() {
        std::thread::sleep(Duration::from_millis(1));
        let p = Instant::now();
        s.poll_imports();
        ui += p.elapsed();
        worst = worst.max(p.elapsed());
    }
    crate::importer::IMPORT_ASYNC_IN_TESTS.with(|c| c.set(false));
    eprintln!("longest single UI-thread step: {worst:?}");
    eprintln!(
        "import {} files: UI thread blocked {:?}, all items ready {:?} ({} items)",
        paths.len(),
        ui,
        t.elapsed(),
        s.items.len()
    );
}

#[test]
#[ignore]
fn perf_bench_order_sheet() {
    let mut s = State::default();
    if !scenes::order_sheet(&mut s, true) {
        eprintln!("OPENDTF_SCENE_ART not set");
        return;
    }
    eprintln!("order sheet: {} items", s.items.len());
    let d = per_call(200, || {
        std::hint::black_box(s.is_dirty());
    });
    eprintln!("is_dirty (unchanged sheet): {d:?}");
    let mut k = 0.0;
    let d = per_call(200, || {
        k += 0.1;
        s.items[0].x_mm = k;
        std::hint::black_box(s.is_dirty());
    });
    eprintln!("is_dirty (after a move): {d:?}");
    // A drag: the layout changes every frame.
    let base = s.items[3].x_mm;
    let d = per_call(50, || {
        k += 0.1;
        s.items[3].x_mm = base + (k % 3.0);
        std::hint::black_box(s.ink_overlaps());
    });
    eprintln!("ink_overlaps (layout changed, no gesture): {d:?}");
    s.items[3].x_mm = base;
    let d = per_call(200, || {
        std::hint::black_box(s.ink_overlaps());
    });
    eprintln!("ink_overlaps (cached): {d:?}");
    // A drag frame as the view sees it: a move, then one call per item.
    let n = s.items.len();
    let frame = |s: &mut State, k: &mut f32| {
        *k += 0.1;
        s.items[3].x_mm = base + (*k % 3.0);
        for _ in 0..n {
            std::hint::black_box(s.ink_overlaps());
        }
    };
    let d = per_call(50, || frame(&mut s, &mut k));
    eprintln!("drag frame, no gesture flag (view asks per item): {d:?}");
    s.gesture = Some(crate::Gesture::Move {
        x: 0.0,
        y: 0.0,
        collapse: None,
    });
    let d = per_call(50, || frame(&mut s, &mut k));
    eprintln!("drag frame during a gesture: {d:?}");
    s.gesture = None;
    let d = per_call(20, || {
        std::hint::black_box(State::default());
    });
    eprintln!("State::default(): {d:?}");
}

#[test]
#[ignore]
fn perf_bench_queue() {
    let mut s = State::default();
    if !scenes::order_sheet(&mut s, true) {
        eprintln!("OPENDTF_SCENE_ART not set");
        return;
    }
    let dir = std::env::temp_dir().join(format!("opendtf-bench-queue-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    s.jobs.dir = Some(dir.clone());
    crate::queue::QUEUE_WRITER_IN_TESTS.with(|c| c.set(true));
    let t = Instant::now();
    s.add_to_queue();
    eprintln!("add_to_queue (order sheet): {:?}", t.elapsed());
    let t = Instant::now();
    s.add_copies_to_queue(20);
    eprintln!("add 20 copies to the queue: {:?}", t.elapsed());
    // A long history: one more job ending saves it.
    for _ in 0..499 {
        let id = s.jobs.jobs[0].info.id;
        let mut e = crate::queue::HistoryEntry {
            info: s.jobs.jobs[0].info.clone(),
            ended: 0,
            secs: 60.0,
            outcome: crate::queue::Outcome::Printed,
            thumb: None,
            input: None,
        };
        e.info.id = id;
        s.jobs.record(e);
    }
    s.jobs.save();
    s.jobs.flush();
    let e = s.jobs.history[0].clone();
    s.jobs.record(e);
    let t = Instant::now();
    s.jobs.save();
    eprintln!(
        "save after a job ends (500-entry history): {:?}",
        t.elapsed()
    );
    s.jobs.flush();
    let _ = std::fs::remove_dir_all(&dir);
}

// ── undo memory ───────────────────────────────────────────────────────

fn photo(w: u32, h: u32) -> image::RgbaImage {
    image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([x as u8, y as u8, 90, 255]))
}

#[test]
fn undo_drops_the_oldest_steps_past_its_memory_budget() {
    let mut s = State::default();
    s.items.push(crate::Item::new("a", photo(200, 200), 50.0));
    // Each step replaces the artwork: 160 kB the history alone keeps.
    s.undo_bytes_max = 1_000_000;
    for k in 0..20u8 {
        s.checkpoint();
        let mut img = photo(200, 200);
        img.get_pixel_mut(0, 0).0[0] = k;
        s.items[0].set_source(img);
    }
    // Checked as each step is taken.
    s.checkpoint();
    assert!(s.history_bytes() <= 1_000_000, "{}", s.history_bytes());
    assert!(s.undo.len() < 20 && s.undo.len() >= 2, "{}", s.undo.len());
    // What's left still undoes, newest first.
    let before = s.undo.len();
    assert!(s.undo());
    assert_eq!(s.undo.len(), before - 1);
}

#[test]
fn moves_cost_the_history_no_image_memory() {
    let mut s = State::default();
    s.items.push(crate::Item::new("a", photo(300, 300), 50.0));
    s.undo_bytes_max = 1;
    for k in 0..30 {
        s.checkpoint();
        s.items[0].x_mm = k as f32;
    }
    assert_eq!(s.history_bytes(), 0, "every step shares the sheet's images");
    assert_eq!(s.undo.len(), 30);
}

#[test]
fn garment_proofs_are_capped_over_all_items_keeping_the_shown_color() {
    let mut s = State::default();
    let big = |s: &mut State, g: [u8; 3]| {
        for it in &mut s.items {
            let p = it.preview.as_mut().expect("rendered");
            // 64 MB each.
            p.add_proof(
                g,
                rune::Pixels::from_rgba(4096, 4096, vec![0; 4096 * 4096 * 4]),
            );
        }
    };
    for _ in 0..2 {
        s.items.push(crate::Item::new("a", photo(20, 20), 20.0));
    }
    crate::scenes::render_all_now(&mut s);
    for g in [[1, 0, 0], [2, 0, 0], [3, 0, 0]] {
        big(&mut s, g);
    }
    s.print.garment = Some([1, 0, 0]);
    s.trim_proofs();
    let left: Vec<Vec<[u8; 3]>> = s
        .items
        .iter()
        .map(|it| {
            it.preview
                .as_ref()
                .unwrap()
                .proofs
                .iter()
                .map(|g| g.garment)
                .collect()
        })
        .collect();
    let total: usize = left.iter().map(Vec::len).sum();
    assert!(total * 64 <= 256, "{left:?}");
    assert!(left.iter().all(|v| v.contains(&[1, 0, 0])), "{left:?}");
    assert!(
        left.iter().all(|v| !v.contains(&[2, 0, 0])),
        "oldest first: {left:?}"
    );
}

// ── queue files ───────────────────────────────────────────────────────

use crate::queue::{HistoryEntry, Outcome, Queue};

fn queue_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("opendtf-perf-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn entry(q: &mut Queue) -> HistoryEntry {
    let id = q.new_id();
    HistoryEntry {
        info: crate::queue::JobInfo {
            id,
            name: format!("job {id}"),
            ..Default::default()
        },
        ended: id as i64,
        secs: 1.0,
        outcome: Outcome::Printed,
        thumb: None,
        input: None,
    }
}

fn lines(p: &std::path::Path) -> usize {
    std::fs::read_to_string(p).map_or(0, |t| t.lines().count())
}

#[test]
fn the_history_is_appended_on_the_writer_thread_and_compacted() {
    crate::queue::QUEUE_WRITER_IN_TESTS.with(|c| c.set(true));
    let dir = queue_dir("jsonl");
    let file = dir.join("history.jsonl");
    let mut q = Queue::default();
    q.dir = Some(dir.clone());
    for _ in 0..3 {
        let e = entry(&mut q);
        q.record(e);
        q.save();
    }
    q.flush();
    assert_eq!(lines(&file), 4, "a header and one line per job");
    // A removal rewrites the file.
    let gone = q.history[1].info.id;
    q.remove_history(gone);
    q.save();
    q.flush();
    assert_eq!(lines(&file), 3);
    assert_eq!(Queue::load(&dir).history, q.history);
    // Past twice the cap, the file is rewritten to the entries kept.
    for _ in 0..crate::queue::HISTORY_MAX * 2 {
        let e = entry(&mut q);
        q.record(e);
        q.save();
    }
    q.flush();
    assert!(
        lines(&file) <= crate::queue::HISTORY_MAX * 2,
        "{}",
        lines(&file)
    );
    let back = Queue::load(&dir);
    assert_eq!(back.history, q.history);
    assert_eq!(back.history.len(), crate::queue::HISTORY_MAX);
    assert!(q.take_save_error().is_none());
    crate::queue::QUEUE_WRITER_IN_TESTS.with(|c| c.set(false));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_old_history_json_is_read_and_replaced() {
    let dir = queue_dir("legacy");
    let mut q = Queue::default();
    for _ in 0..4 {
        let e = entry(&mut q);
        q.record(e);
    }
    let old = serde_json::json!({ "version": 1, "entries": q.history });
    std::fs::write(dir.join("history.json"), old.to_string()).unwrap();
    let mut back = Queue::load(&dir);
    assert_eq!(back.history, q.history);
    back.save();
    assert!(!dir.join("history.json").exists());
    assert_eq!(Queue::load(&dir).history, q.history);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_torn_last_line_loses_only_that_entry() {
    let dir = queue_dir("torn");
    let mut q = Queue::default();
    q.dir = Some(dir.clone());
    for _ in 0..3 {
        let e = entry(&mut q);
        q.record(e);
        q.save();
    }
    let p = dir.join("history.jsonl");
    let mut t = std::fs::read_to_string(&p).unwrap();
    t.truncate(t.len() - 10);
    std::fs::write(&p, t).unwrap();
    assert_eq!(Queue::load(&dir).history, q.history[..2]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn copies_share_one_snapshot_and_thumbnails_load_in_the_background() {
    let dir = queue_dir("copies");
    let mut s = State::default();
    s.jobs.dir = Some(dir.clone());
    let mut it = crate::Item::new("badge.png", photo(120, 80), 40.0);
    it.x_mm = 5.0;
    s.items.push(it);
    crate::scenes::render_all_now(&mut s);
    s.add_copies_to_queue(5);
    assert_eq!(s.jobs.jobs.len(), 5);
    let files: Vec<_> = std::fs::read_dir(dir.join("jobs")).unwrap().collect();
    assert_eq!(files.len(), 1, "one snapshot for five copies");
    let first = s.jobs.jobs[0].info.id;
    assert!(s.jobs.jobs.iter().all(|j| j.info.files_id() == first));
    // Each copy prints from it, after a restart too.
    let mut t = State {
        jobs: Queue::load(&dir),
        ..Default::default()
    };
    assert!(
        t.jobs.jobs.iter().all(|j| j.thumb.is_none()),
        "not read at launch"
    );
    let last = t.jobs.jobs[4].info.id;
    assert_eq!(t.input_from_snapshot(last).unwrap().sheet.len(), 1);
    let at = Instant::now();
    while t.jobs.jobs.iter().any(|j| j.thumb.is_none()) {
        assert!(at.elapsed() < Duration::from_secs(10));
        t.jobs.poll_thumbs();
        std::thread::sleep(Duration::from_millis(2));
    }
    // Removing copies keeps the file until the last one goes.
    let ids: Vec<_> = t.jobs.jobs.iter().map(|j| j.info.id).collect();
    for (k, id) in ids.iter().enumerate() {
        assert!(Queue::snapshot_path(&dir, first).is_file(), "copy {k}");
        t.queue_remove(*id);
    }
    assert!(!Queue::snapshot_path(&dir, first).exists());
    let _ = std::fs::remove_dir_all(&dir);
}
