//! Print-path, pause/cancel, jog and feed tests on the simulated board
//! behind the real wire protocol ([`crate::sim_wire`]). The simulator checks
//! its own rules (tray-down interlock, travel range, pump with moving
//! motors, arming, data on the board, flash, …) independently of the code
//! under test. No test opens USB.

use std::sync::Arc;
use std::time::Duration;

use opendtf_protocol::motion::Direction;
use opendtf_protocol::pass::{DEFAULT_ORIGIN, Pass, margin_mm_to_origin};

use crate::control::{JobControl, Phase};
use crate::jog::mm_to_counts;
use crate::maint::is_flash;
use crate::maint::sim::{Armed, Sim};
use crate::one_pass::PassError;
use crate::printer::Printer;
use crate::sim_wire::{SimHandle, sim_printer};

use opendtf_protocol::pass::PrintSpeed;

type Job = Vec<(Pass, Vec<u8>)>;

fn job(n: usize) -> Job {
    job_at(n, PrintSpeed::High)
}

fn job_at(n: usize, speed: PrintSpeed) -> Job {
    (0..n)
        .map(|k| {
            let p = Pass {
                x0: 0,
                x1: 400 + 16 * k as u32,
                direction: if k % 2 == 0 {
                    Direction::Away
                } else {
                    Direction::Toward
                },
                origin: DEFAULT_ORIGIN,
                speed,
                home_adjust: 0,
                model: opendtf_protocol::model::PrinterModel::Pro,
            };
            let b = p.empty_buffer();
            (p, b)
        })
        .collect()
}

fn expected(passes: &[(Pass, Vec<u8>)]) -> Vec<Armed> {
    passes
        .iter()
        .map(|(p, _)| Armed {
            fire_start: p.fire_start(),
            columns: p.columns(),
            away: p.direction == Direction::Away,
        })
        .collect()
}

/// Run `n` passes with `ctl`; `on_line` sees every log line and may act on
/// `ctl` (and on the simulator), as the UI would between two driver steps.
fn run(
    n: usize,
    ctl: &Arc<JobControl>,
    on_line: impl FnMut(&str, &JobControl, &SimHandle),
) -> (Result<(), PassError>, Vec<String>, SimHandle, Job) {
    run_at(n, PrintSpeed::High, ctl, on_line)
}

fn run_at(
    n: usize,
    speed: PrintSpeed,
    ctl: &Arc<JobControl>,
    on_line: impl FnMut(&str, &JobControl, &SimHandle),
) -> (Result<(), PassError>, Vec<String>, SimHandle, Job) {
    run_feeds(&vec![202; n], speed, ctl, on_line)
}

thread_local! {
    /// Run the next jobs as before 1.11: a reposition before every pass
    /// whose pre-roll differs (to compare with what skipping saves).
    static ALWAYS_REPOSITION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// [`run_at`] with a feed after each pass (one pass per feed).
fn run_feeds(
    feeds: &[u32],
    speed: PrintSpeed,
    ctl: &Arc<JobControl>,
    mut on_line: impl FnMut(&str, &JobControl, &SimHandle),
) -> (Result<(), PassError>, Vec<String>, SimHandle, Job) {
    let n = feeds.len();
    let (mut p, sim) = sim_printer(13_000);
    p.always_reposition = ALWAYS_REPOSITION.with(|c| c.get());
    let passes = job_at(n, speed);
    let geometry: Vec<Pass> = passes.iter().map(|g| g.0).collect();
    let mut it = passes.clone().into_iter();
    let mut next = || it.next();
    let mut lines = Vec::new();
    let c = ctl.clone();
    let s = sim.clone();
    let r = p.print_stream_ctl(
        &geometry,
        feeds,
        &mut next,
        &mut |l| {
            lines.push(l.to_string());
            on_line(l, &c, &s);
        },
        ctl,
    );
    drop(p);
    (r, lines, sim, passes)
}

/// Safe at rest + no flash ever written + the travel range held.
fn assert_safe(s: &Sim, lines: &[String]) {
    if let Err(e) = s.safe_at_rest() {
        panic!("{e}\n{}", lines.join("\n"));
    }
    assert!(s.writes.iter().all(|w| !is_flash(w.addr)), "flash written");
    assert!(
        s.x_min >= -50.0 && s.x_max <= 13_000.0,
        "{}..{}",
        s.x_min,
        s.x_max
    );
}

#[test]
fn a_plain_job_prints_every_pass_once_and_ends_capped() {
    let ctl = Arc::new(JobControl::new());
    let (r, lines, sim, passes) = run(6, &ctl, |_, _, _| {});
    let s = sim.lock().unwrap();
    assert!(r.is_ok(), "{r:?}\n{}", lines.join("\n"));
    assert_eq!(s.passes_done, expected(&passes));
    assert_eq!(s.feeds, vec![202; 6]);
    assert_eq!(ctl.phase(), Phase::Ended);
    assert_safe(&s, &lines);
    assert!(s.panel.iter().any(|l| l.starts_with("Print 100.00%")));
}

/// The original M1630's job moves as Wellprint's (ben-r5): the tray lowered
/// 2350 from the cap (to 1000), its pre-roll move (1600, 13 649 728) and its
/// end-of-job return (850, 24 873 481); the spit is shorter than the Pro's.
#[test]
fn an_original_job_uses_wellprints_tray_spit_and_moves() {
    use opendtf_protocol::model::PrinterModel;
    let run = |model: PrinterModel| {
        let passes = job(4);
        let geometry: Vec<Pass> = passes.iter().map(|g| g.0).collect();
        let (mut p, sim) = sim_printer(13_600);
        p.set_model(model);
        // Repositions happen (a pass whose run-up doesn't suffice).
        p.always_reposition = true;
        sim.lock().unwrap().model = model;
        let mut it = passes.into_iter();
        let mut lines = Vec::new();
        let r = p.print_stream_ctl(
            &geometry,
            &[202; 4],
            &mut || it.next(),
            &mut |l| lines.push(l.to_string()),
            &JobControl::new(),
        );
        drop(p);
        assert!(r.is_ok(), "{r:?}");
        let s = sim.lock().unwrap();
        let w: Vec<(u16, u8)> = s.writes.iter().map(|w| (w.addr, w.val)).collect();
        let pumped: f64 = lines
            .iter()
            .find_map(|l| {
                l.strip_prefix("pump ran ")
                    .and_then(|x| x.trim_end_matches(" s").parse().ok())
            })
            .unwrap();
        (w, pumped)
    };
    let has = |w: &[(u16, u8)], base: u16, v: u32| {
        let b = v.to_le_bytes();
        w.windows(4)
            .any(|x| (0..4).all(|k| x[k] == (base + k as u16, b[k])))
    };
    let (o, o_pump) = run(PrinterModel::Original);
    assert!(has(&o, 0x4054, 2_350), "tray lowered to 1000");
    assert!(has(&o, 0x405C, 13_649_728), "Wellprint's pre-roll move");
    assert!(has(&o, 0x405C, 24_873_481), "Wellprint's end-of-job return");
    let (p, p_pump) = run(PrinterModel::Pro);
    assert!(
        has(&p, 0x4054, 1_450) && !has(&p, 0x405C, 24_873_481),
        "the Pro unchanged"
    );
    assert!(
        o_pump < p_pump && o_pump < 4.6,
        "spit {o_pump} s vs the Pro's {p_pump} s"
    );
}

/// The original M1630's profile keeps the white circulation off (as
/// Wellprint does): a job never turns it on, it writes the off values.
#[test]
fn an_original_job_keeps_the_white_circulation_off() {
    use opendtf_protocol::model::PrinterModel;
    let passes = job(2);
    let geometry: Vec<Pass> = passes.iter().map(|g| g.0).collect();
    let (mut p, sim) = sim_printer(13_600);
    p.set_model(PrinterModel::Original);
    sim.lock().unwrap().model = PrinterModel::Original;
    let mut it = passes.into_iter();
    let r = p.print_stream_ctl(
        &geometry,
        &[202, 202],
        &mut || it.next(),
        &mut |_| {},
        &JobControl::new(),
    );
    drop(p);
    assert!(r.is_ok(), "{r:?}");
    let s = sim.lock().unwrap();
    let w: Vec<(u16, u8)> = s.writes.iter().map(|w| (w.addr, w.val)).collect();
    assert!(!w.contains(&(0x4A0F, 0x20)), "never on");
    let off = w.iter().rposition(|x| *x == (0x4A0F, 0x00)).unwrap();
    assert_eq!(
        w[off..off + 5],
        opendtf_protocol::startup_m1630::WHITE_LOOP_OFF
    );
}

#[test]
fn a_job_turns_the_white_circulation_back_on_with_the_users_timing() {
    let t = crate::maint::WhiteTiming {
        loop_every_min: 600,
        loop_for_s: 90,
        stir_every_min: 20,
        stir_for_s: 45,
    };
    let passes = job(2);
    let geometry: Vec<Pass> = passes.iter().map(|g| g.0).collect();
    let (mut p, sim) = sim_printer(13_000);
    p.set_white_ink(t);
    let mut it = passes.into_iter();
    let r = p.print_stream_ctl(
        &geometry,
        &[202, 202],
        &mut || it.next(),
        &mut |_| {},
        &JobControl::new(),
    );
    drop(p);
    assert!(r.is_ok(), "{r:?}");
    let s = sim.lock().unwrap();
    let w: Vec<(u16, u8)> = s.writes.iter().map(|w| (w.addr, w.val)).collect();
    let last_on = w.iter().rposition(|x| *x == (0x4A0F, 0x20)).unwrap();
    assert_eq!(w[last_on..last_on + 5], t.loop_on());
    // The circulation only, as the vendor: the stir set is not rewritten.
    assert!(!w.iter().any(|(a, _)| (0x40C3..=0x40C6).contains(a)));
    // An invalid timing falls back to the vendor's.
    let (mut p, _) = sim_printer(13_000);
    p.set_white_ink(crate::maint::WhiteTiming {
        loop_for_s: 500,
        ..t
    });
    assert_eq!(p.white_ink(), crate::maint::WhiteTiming::default());
}

#[test]
fn cancel_at_every_pass_boundary_ends_safe() {
    let n = 6;
    for b in 1..n {
        let ctl = Arc::new(JobControl::new());
        let tag = format!("pass {b}/{n}:");
        let (r, lines, sim, passes) = run(n, &ctl, |l, c, _| {
            if l.starts_with(&tag) {
                c.cancel();
            }
        });
        let s = sim.lock().unwrap();
        assert!(
            matches!(r, Err(PassError::Canceled)),
            "boundary {b}: {r:?}\n{}",
            lines.join("\n")
        );
        // Exactly the passes before the boundary, none after.
        assert_eq!(s.passes_done, expected(&passes[..b]), "boundary {b}");
        assert_safe(&s, &lines);
        assert_eq!(ctl.phase(), Phase::Ended);
        assert!(lines.iter().any(|l| l.starts_with("canceled: pump off")));
        // The panel said so, in order.
        let i = s.panel.iter().position(|l| l.contains("Canceling..."));
        let j = s.panel.iter().position(|l| l.starts_with("Canceled"));
        assert!(i.is_some() && j > i, "{:?}", s.panel);
        // After the cancel, nothing was armed again.
        let at = s
            .events
            .iter()
            .position(|e| e.contains("Canceling"))
            .unwrap();
        assert!(
            !s.events[at..].iter().any(|e| e.starts_with("arm ")),
            "armed after cancel"
        );
    }
}

#[test]
fn cancel_on_the_last_pass_lets_the_job_finish_normally() {
    let ctl = Arc::new(JobControl::new());
    let (r, lines, sim, passes) = run(3, &ctl, |l, c, _| {
        if l.starts_with("pass 3/3:") {
            c.cancel();
        }
    });
    let s = sim.lock().unwrap();
    // Nothing left to stop: the job ends with its own park and cap.
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(s.passes_done, expected(&passes));
    assert_safe(&s, &lines);
}

#[test]
fn cancel_during_the_job_start_pump_window_switches_the_pump_off_first() {
    let ctl = Arc::new(JobControl::new());
    let (r, lines, sim, _) = run(4, &ctl, |l, c, _| {
        if l.starts_with("head-board set-up") {
            c.cancel();
        }
    });
    let s = sim.lock().unwrap();
    assert!(matches!(r, Err(PassError::Canceled)), "{r:?}");
    assert!(s.passes_done.is_empty());
    assert_eq!(s.pump_runs.len(), 1);
    assert!(s.pump_runs[0] < 500, "pump ran {} ms", s.pump_runs[0]);
    // The head block (410B=DE) was left before anything moved.
    assert!(s.events.iter().any(|e| e.starts_with("head block left")));
    assert_safe(&s, &lines);
}

#[test]
fn cancel_before_the_start_moves_nothing() {
    let ctl = Arc::new(JobControl::new());
    ctl.cancel();
    let (r, _lines, sim, _) = run(3, &ctl, |_, _, _| {});
    let s = sim.lock().unwrap();
    assert!(matches!(r, Err(PassError::Canceled)));
    // Only the connection's pump-off (Drop guard) reached the board.
    assert!(
        s.writes
            .iter()
            .all(|w| w.addr == 0x401E || w.addr == 0x401F),
        "{:?}",
        s.writes
    );
    assert!(s.events.is_empty(), "{:?}", s.events);
}

#[test]
fn pause_and_resume_prints_every_pass_exactly_once() {
    let n = 6;
    for b in 1..n {
        let ctl = Arc::new(JobControl::new());
        ctl.set_park_after(None);
        let tag = format!("pass {b}/{n}:");
        let mut seen_paused = false;
        let (r, lines, sim, passes) = run(n, &ctl, |l, c, s| {
            if l.starts_with(&tag) {
                c.pause();
                assert_eq!(c.phase(), Phase::Pausing);
            }
            if l.starts_with("paused after") {
                assert_eq!(c.phase(), Phase::Paused);
                // The safe point: nothing armed, feed idle, carriage still.
                let s = s.lock().unwrap();
                assert!(s.armed.is_none() && !s.feeding() && !s.moving() && !s.pump_on());
                drop(s);
                seen_paused = true;
                c.resume();
            }
        });
        assert!(seen_paused, "boundary {b}");
        let s = sim.lock().unwrap();
        assert!(r.is_ok(), "boundary {b}: {r:?}\n{}", lines.join("\n"));
        assert_eq!(s.passes_done, expected(&passes), "boundary {b}");
        assert_eq!(s.feeds.len(), n);
        assert_safe(&s, &lines);
        assert!(s.panel.iter().any(|l| l.contains("Paused")));
        assert_eq!(ctl.phase(), Phase::Ended);
    }
}

#[test]
fn a_long_pause_parks_and_caps_then_resumes_every_pass_exactly_once() {
    let n = 6;
    let ctl = Arc::new(JobControl::new());
    ctl.set_park_after(Some(Duration::from_secs(60)));
    let mut capped_state = None;
    let (r, lines, sim, passes) = run(n, &ctl, |l, c, s| {
        if l.starts_with("pass 3/6:") {
            c.pause();
        }
        if l == "paused: head capped" {
            capped_state = Some(c.phase());
            assert!(s.lock().unwrap().capped_now());
            assert!(!s.lock().unwrap().head_enabled());
            c.resume();
        }
    });
    let s = sim.lock().unwrap();
    assert!(r.is_ok(), "{r:?}\n{}", lines.join("\n"));
    assert_eq!(capped_state, Some(Phase::PausedCapped));
    assert_eq!(s.passes_done, expected(&passes));
    assert_safe(&s, &lines);
    // It really capped in between (tray up 3350 at the pause and at the job
    // end), then uncapped before the remaining 3 passes were armed.
    let ups: Vec<usize> = s
        .events
        .iter()
        .enumerate()
        .filter(|(_, e)| *e == "tray up 3350")
        .map(|(i, _)| i)
        .collect();
    assert_eq!(ups.len(), 2, "{:#?}", s.events);
    let arms_after_cap = s.events[ups[0]..]
        .iter()
        .filter(|e| e.starts_with("arm "))
        .count();
    assert_eq!(arms_after_cap, 3);
    // Waited the 60 s before capping.
    let paused = lines
        .iter()
        .find(|l| l.starts_with("paused for "))
        .expect("park line");
    let secs: f64 = paused["paused for ".len()..]
        .split(' ')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!(secs >= 60.0, "{paused}");
}

#[test]
fn cancel_while_paused_ends_safe_both_uncapped_and_capped() {
    for park in [None, Some(Duration::from_secs(60))] {
        let ctl = Arc::new(JobControl::new());
        ctl.set_park_after(park);
        let (r, lines, sim, passes) = run(5, &ctl, |l, c, _| {
            if l.starts_with("pass 2/5:") {
                c.pause();
            }
            if (park.is_none() && l.starts_with("paused after")) || l == "paused: head capped" {
                c.cancel();
            }
        });
        let s = sim.lock().unwrap();
        assert!(matches!(r, Err(PassError::Canceled)), "{park:?}: {r:?}");
        assert_eq!(s.passes_done, expected(&passes[..2]));
        assert_safe(&s, &lines);
    }
}

#[test]
fn resume_refuses_when_the_carriage_moved_while_paused() {
    let ctl = Arc::new(JobControl::new());
    ctl.set_park_after(None);
    let (r, lines, sim, _) = run(4, &ctl, |l, c, s| {
        if l.starts_with("pass 1/4:") {
            c.pause();
        }
        if l.starts_with("paused after") {
            // Someone pushed the carriage by hand while paused.
            s.lock().unwrap().x -= 300.0;
            c.resume();
        }
    });
    let s = sim.lock().unwrap();
    let e = r.unwrap_err().to_string();
    assert!(e.contains("moved while paused"), "{e}");
    assert_eq!(s.passes_done.len(), 1, "no pass after the refusal");
    assert_safe(&s, &lines);
}

#[test]
fn a_usb_failure_at_every_point_of_a_paused_job_never_leaves_the_pump_on() {
    // Count the ops of a full pause/resume job, then fail each in turn.
    let ctl = Arc::new(JobControl::new());
    ctl.set_park_after(Some(Duration::from_secs(60)));
    let script = |l: &str, c: &JobControl, _: &SimHandle| {
        if l.starts_with("pass 1/3:") {
            c.pause();
        }
        if l == "paused: head capped" {
            c.resume();
        }
    };
    let (r, _, sim, _) = run(3, &ctl, script);
    assert!(r.is_ok());
    let total = sim.lock().unwrap().ops();
    for at in (0..total).step_by(3) {
        let ctl = Arc::new(JobControl::new());
        ctl.set_park_after(Some(Duration::from_secs(60)));
        let (mut p, sim) = sim_printer(13_000);
        sim.lock().unwrap().fail_op = Some(at);
        let passes = job(3);
        let geometry: Vec<Pass> = passes.iter().map(|g| g.0).collect();
        let mut it = passes.clone().into_iter();
        let mut next = || it.next();
        let c = ctl.clone();
        let s = sim.clone();
        let mut lines = Vec::new();
        let _ = p.print_stream_ctl(
            &geometry,
            &[202; 3],
            &mut next,
            &mut |l| {
                lines.push(l.to_string());
                script(l, &c, &s)
            },
            &ctl,
        );
        drop(p);
        let s = sim.lock().unwrap();
        assert!(!s.pump_on(), "pump on after a failure at op {at}");
        assert!(
            s.armed.is_none(),
            "armed after a failure at op {at}\n{}\n{:#?}",
            lines.join("\n"),
            s.events
        );
        assert!(
            s.violations.is_empty(),
            "op {at}: {:?}\n{}\n{:#?}",
            s.violations,
            lines.join("\n"),
            s.events
        );
    }
}

#[test]
fn a_failed_idle_strobe_never_re_runs_the_previous_move() {
    // The `n`th `400B=40` (the idle strobe right after a home-ward move's
    // start strobe `41`) fails, for each of the job's first 8: `400B` keeps
    // `41`, which the next move must not write back.
    for n in 0..8 {
        let (mut p, sim) = sim_printer(13_000);
        sim.lock().unwrap().fail_write = Some((0x400B, 0x40, n));
        let passes = job(4);
        let refs: Vec<(Pass, &[u8])> = passes.iter().map(|(p, b)| (*p, b.as_slice())).collect();
        let mut lines = Vec::new();
        let _ = p.print_passes(&refs, &[202; 4], &mut |l| lines.push(l.to_string()));
        drop(p);
        let s = sim.lock().unwrap();
        assert!(
            s.violations.is_empty(),
            "n={n}: {:?}\n{}",
            s.violations,
            lines.join("\n")
        );
        assert!(s.x_min >= -20.0, "n={n}: carriage reached {}", s.x_min);
        s.safe_at_rest().unwrap();
    }
}

// ── jog, feed, home & cap ───────────────────────────────────────────────

fn manual() -> (Printer, SimHandle) {
    sim_printer(13_000)
}

#[test]
fn jog_lowers_the_tray_first_and_checks_the_arrival() {
    let (mut p, sim) = manual();
    let mut lines = Vec::new();
    let got = p
        .jog(mm_to_counts(20.0), &mut |l| lines.push(l.to_string()))
        .unwrap();
    assert!((got - (2 + 567)).abs() <= 15, "{got}");
    let s = sim.lock().unwrap();
    assert!(s.violations.is_empty(), "{:?}", s.violations);
    let tray = s.events.iter().position(|e| e.starts_with("tray down"));
    let x = s.events.iter().position(|e| e.starts_with("x away"));
    assert!(tray.is_some() && x > tray, "{:?}", s.events);
    assert!(!s.pump_on() && !s.head_enabled() && s.armed.is_none());
}

#[test]
fn jog_never_exceeds_the_travel_limits() {
    let (mut p, sim) = manual();
    let mut log = |_: &str| {};
    // March out in 50 mm steps until refused at the far limit.
    let mut refused = None;
    for _ in 0..20 {
        if let Err(e) = p.jog(mm_to_counts(50.0), &mut log) {
            refused = Some(e.to_string());
            break;
        }
    }
    assert!(refused.unwrap().contains("limit"));
    {
        let s = sim.lock().unwrap();
        assert!(s.x_max <= 13_000.0 + 15.0, "x_max {}", s.x_max);
        assert!(s.x_max >= 12_980.0, "reached the limit: {}", s.x_max);
        assert!(s.violations.is_empty(), "{:?}", s.violations);
    }
    // And back toward home until refused at the home-side limit (40).
    let mut refused = None;
    for _ in 0..20 {
        if let Err(e) = p.jog(-mm_to_counts(50.0), &mut log) {
            refused = Some(e.to_string());
            break;
        }
    }
    assert!(refused.unwrap().contains("limit"));
    let s = sim.lock().unwrap();
    assert!(
        (40.0 - 15.0..=40.0 + 15.0).contains(&s.x),
        "stopped at {}",
        s.x
    );
    assert!(s.violations.is_empty(), "{:?}", s.violations);
}

#[test]
fn jog_refuses_implausible_starts_blocking_states_and_a_stuck_tray() {
    let mut log = |_: &str| {};
    // Position not trusted.
    let (mut p, sim) = manual();
    sim.lock().unwrap().x = 20_000.0;
    let e = p.jog(142, &mut log).unwrap_err().to_string();
    assert!(e.contains("not plausible"), "{e}");
    assert!(
        !sim.lock()
            .unwrap()
            .events
            .iter()
            .any(|e| e.starts_with("x "))
    );
    // Blocking state (safety stop).
    let (mut p, sim) = manual();
    sim.lock().unwrap().set_status(0x37);
    assert!(
        p.jog(142, &mut log)
            .unwrap_err()
            .to_string()
            .contains("blocking")
    );
    assert!(
        !sim.lock()
            .unwrap()
            .events
            .iter()
            .any(|e| e.starts_with("x "))
    );
    // A stuck tray: the carriage never moves with the tray up.
    let (mut p, sim) = manual();
    sim.lock().unwrap().tray_stuck = true;
    assert!(p.jog(142, &mut log).is_err());
    let s = sim.lock().unwrap();
    assert!(
        !s.events.iter().any(|e| e.starts_with("x ")),
        "{:?}",
        s.events
    );
    assert!(s.violations.is_empty(), "{:?}", s.violations);
}

#[test]
fn home_and_cap_after_jogs_ends_capped() {
    let (mut p, sim) = manual();
    let mut log = |_: &str| {};
    p.jog(mm_to_counts(50.0), &mut log).unwrap();
    p.jog(mm_to_counts(50.0), &mut log).unwrap();
    p.home_and_cap(&mut log).unwrap();
    drop(p);
    sim.lock().unwrap().safe_at_rest().unwrap();
}

#[test]
fn feed_runs_moves_of_at_most_5_mm_each_confirmed() {
    let (mut p, sim) = manual();
    let steps = p.feed_film(12.0, &mut |_| {}).unwrap();
    {
        let s = sim.lock().unwrap();
        assert_eq!(s.feeds.len(), 3, "{:?}", s.feeds);
        assert!(s.feeds.iter().all(|&f| f <= 1_434));
        assert_eq!(s.feeds.iter().sum::<u32>(), steps);
        assert!(s.violations.is_empty(), "{:?}", s.violations);
        // Nothing else moved.
        assert!(
            !s.events
                .iter()
                .any(|e| e.starts_with("x ") || e.starts_with("tray"))
        );
    }
    // Reverse and oversize feeds are refused before any I/O.
    let n = sim.lock().unwrap().writes.len();
    assert!(p.feed_film(-5.0, &mut |_| {}).is_err());
    assert!(p.feed_film(500.0, &mut |_| {}).is_err());
    assert_eq!(sim.lock().unwrap().writes.len(), n);
}

// ── unidirectional printing (CAPTURE009 §2) ─────────────────────────────

use opendtf_protocol::weave::PrintDirection;

/// A unidirectional job: every pass away from home, varying widths.
fn uni_job(n: usize) -> Job {
    uni_job_at(n, PrintSpeed::High)
}

fn uni_job_at(n: usize, speed: PrintSpeed) -> Job {
    (0..n)
        .map(|k| {
            let p = Pass {
                x0: 16 * (k as u32 % 3),
                x1: 400 + 16 * k as u32,
                direction: Direction::Away,
                origin: DEFAULT_ORIGIN,
                speed,
                home_adjust: 0,
                model: opendtf_protocol::model::PrinterModel::Pro,
            };
            let b = p.empty_buffer();
            (p, b)
        })
        .collect()
}

fn run_uni(
    n: usize,
    ctl: &Arc<JobControl>,
    fail_op: Option<usize>,
    on_line: impl FnMut(&str, &JobControl, &SimHandle),
) -> (Result<(), PassError>, Vec<String>, SimHandle, Job) {
    run_uni_at(n, PrintSpeed::High, ctl, fail_op, on_line)
}

fn run_uni_at(
    n: usize,
    speed: PrintSpeed,
    ctl: &Arc<JobControl>,
    fail_op: Option<usize>,
    mut on_line: impl FnMut(&str, &JobControl, &SimHandle),
) -> (Result<(), PassError>, Vec<String>, SimHandle, Job) {
    let (mut p, sim) = sim_printer(13_000);
    sim.lock().unwrap().fail_op = fail_op;
    let passes = uni_job_at(n, speed);
    let geometry: Vec<Pass> = passes.iter().map(|g| g.0).collect();
    let mut it = passes.clone().into_iter();
    let mut next = || it.next();
    let mut lines = Vec::new();
    let c = ctl.clone();
    let s = sim.clone();
    let r = p.print_stream_dir(
        &geometry,
        &vec![202; n],
        &mut next,
        &mut |l| {
            lines.push(l.to_string());
            on_line(l, &c, &s);
        },
        ctl,
        PrintDirection::Unidirectional,
    );
    drop(p);
    (r, lines, sim, passes)
}

/// Every home-ward X move happens with nothing armed (the last pass event
/// before it is a completed pass). Returns the number of return moves
/// (divider 13 649 366 written to 405C..405F).
fn assert_returns_never_fire(s: &Sim) -> usize {
    let mut armed = false;
    for e in &s.events {
        if e.starts_with("arm ") {
            armed = true;
        } else if e.starts_with("pass done") || e.starts_with("arm cleared") {
            armed = false;
        } else if e.starts_with("x home") {
            assert!(!armed, "home-ward move with a pass armed: {:#?}", s.events);
        }
    }
    s.writes
        .windows(4)
        .filter(|w| w[0].addr == 0x405C && w[3].addr == 0x405F)
        .map(|w| u32::from_le_bytes([w[0].val, w[1].val, w[2].val, w[3].val]))
        .filter(|&d| d == 13_649_366)
        .count()
}

#[test]
fn a_unidirectional_job_prints_every_pass_away_with_returns_in_between() {
    let n = 6;
    let ctl = Arc::new(JobControl::new());
    let (r, lines, sim, passes) = run_uni(n, &ctl, None, |_, _, _| {});
    let s = sim.lock().unwrap();
    assert!(r.is_ok(), "{r:?}\n{}", lines.join("\n"));
    assert_eq!(s.passes_done, expected(&passes), "same passes, same order");
    assert!(s.passes_done.iter().all(|a| a.away));
    assert_eq!(s.feeds, vec![202; n]);
    let returns = assert_returns_never_fire(&s);
    assert_eq!(returns, n - 1, "a return before every pass but the first");
    assert_safe(&s, &lines);
}

#[test]
fn the_same_passes_print_in_the_same_order_bi_and_uni() {
    // Same weave n sequence: only the direction (and the returns) differ.
    let ctl = Arc::new(JobControl::new());
    let (r, _, sim, bi) = run(5, &ctl, |_, _, _| {});
    assert!(r.is_ok());
    let bi_n = sim.lock().unwrap().passes_done.len();
    let (r, _, sim, uni) = run_uni(5, &ctl, None, |_, _, _| {});
    assert!(r.is_ok());
    let s = sim.lock().unwrap();
    assert_eq!(s.passes_done.len(), bi_n);
    assert_eq!(bi.len(), uni.len());
    assert_eq!(s.feeds, vec![202; 5]);
}

#[test]
fn a_unidirectional_job_with_a_toward_pass_is_refused_before_any_io() {
    let (mut p, sim) = sim_printer(13_000);
    let passes = job(3); // alternating directions
    let geometry: Vec<Pass> = passes.iter().map(|g| g.0).collect();
    let mut it = passes.into_iter();
    let mut next = || it.next();
    let e = p
        .print_stream_dir(
            &geometry,
            &[202; 3],
            &mut next,
            &mut |_| {},
            &JobControl::new(),
            PrintDirection::Unidirectional,
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("toward home"), "{e}");
    assert!(sim.lock().unwrap().writes.is_empty());
}

#[test]
fn unidirectional_cancel_and_pause_at_every_boundary_are_safe() {
    let n = 5;
    for b in 1..n {
        // Cancel.
        let ctl = Arc::new(JobControl::new());
        let tag = format!("pass {b}/{n}:");
        let (r, lines, sim, passes) = run_uni(n, &ctl, None, |l, c, _| {
            if l.starts_with(&tag) {
                c.cancel();
            }
        });
        let s = sim.lock().unwrap();
        assert!(matches!(r, Err(PassError::Canceled)), "{b}: {r:?}");
        assert_eq!(s.passes_done, expected(&passes[..b]));
        assert_returns_never_fire(&s);
        assert_safe(&s, &lines);
        drop(s);
        // Pause, then resume (short and capped).
        for park in [None, Some(Duration::from_secs(60))] {
            let ctl = Arc::new(JobControl::new());
            ctl.set_park_after(park);
            let (r, lines, sim, passes) = run_uni(n, &ctl, None, |l, c, _| {
                if l.starts_with(&tag) {
                    c.pause();
                }
                if l.starts_with("paused after") && park.is_none() || l == "paused: head capped" {
                    c.resume();
                }
            });
            let s = sim.lock().unwrap();
            assert!(r.is_ok(), "{b} {park:?}: {r:?}\n{}", lines.join("\n"));
            assert_eq!(s.passes_done, expected(&passes));
            assert!(s.passes_done.iter().all(|a| a.away));
            assert_returns_never_fire(&s);
            assert_safe(&s, &lines);
        }
    }
}

#[test]
fn a_usb_failure_at_every_point_of_a_unidirectional_job_is_safe() {
    let ctl = Arc::new(JobControl::new());
    let (r, _, sim, _) = run_uni(3, &ctl, None, |_, _, _| {});
    assert!(r.is_ok());
    let total = sim.lock().unwrap().ops();
    for at in (0..total).step_by(2) {
        let ctl = Arc::new(JobControl::new());
        let (_, lines, sim, _) = run_uni(3, &ctl, Some(at), |_, _, _| {});
        let s = sim.lock().unwrap();
        assert!(!s.pump_on() && !s.cutter_on(), "op {at}");
        assert!(s.armed.is_none(), "armed after a failure at op {at}");
        assert!(
            s.violations.is_empty(),
            "op {at}: {:?}\n{}",
            s.violations,
            lines.join("\n")
        );
        assert!(s.x_max <= 13_000.0 && s.x_min >= -50.0);
    }
}

#[test]
fn a_job_followed_by_the_automatic_cut_ends_safe() {
    let (mut p, sim) = sim_printer(13_000);
    let passes = uni_job(4);
    let geometry: Vec<Pass> = passes.iter().map(|g| g.0).collect();
    let mut it = passes.clone().into_iter();
    let mut next = || it.next();
    let mut lines = Vec::new();
    let ctl = JobControl::new();
    p.print_stream_dir(
        &geometry,
        &[202; 4],
        &mut next,
        &mut |l| lines.push(l.to_string()),
        &ctl,
        PrintDirection::Unidirectional,
    )
    .unwrap();
    let rep = p.cut(&mut |l| lines.push(l.to_string()), &ctl).unwrap();
    drop(p);
    let s = sim.lock().unwrap();
    assert_eq!(s.passes_done, expected(&passes));
    assert_eq!(rep.fed_steps, 28_665);
    assert_eq!(s.feeds, vec![202, 202, 202, 202, 28_665]);
    assert_eq!(s.reverse_feeds, vec![17_199]);
    assert!(s.x_max <= 12_000.0);
    assert_safe(&s, &lines);
}

// ── front-panel keys during a job (CAPTURE010) ──────────────────────

#[test]
fn panel_return_then_enter_cancels_the_job_safely() {
    let n = 6;
    let ctl = Arc::new(JobControl::new());
    let (r, lines, sim, passes) = run(n, &ctl, |l, _, s| {
        // RETURN pressed during pass 2, ENTER once the question is up.
        if l.starts_with("pass 2/6:") {
            s.lock().unwrap().press_key(0x7E);
        }
        if l.starts_with("panel RETURN: cancel print?") {
            s.lock().unwrap().press_key(0x71);
        }
    });
    let s = sim.lock().unwrap();
    assert!(
        matches!(r, Err(PassError::Canceled)),
        "{r:?}\n{}",
        lines.join("\n")
    );
    // Asked at the boundary after pass 2, confirmed at the next one.
    assert_eq!(s.passes_done, expected(&passes[..3]));
    assert!(lines.iter().any(|l| l == "panel ENTER: cancel confirmed"));
    assert!(lines.iter().any(|l| l.starts_with("canceled: pump off")));
    assert_safe(&s, &lines);
    let q = s.panel.iter().position(|l| l.contains("Cancel print?"));
    let c = s.panel.iter().position(|l| l.starts_with("Canceled"));
    assert!(q.is_some() && c > q, "{:?}", s.panel);
    assert_eq!(s.key_acks, 2);
    assert_eq!(ctl.phase(), Phase::Ended);
}

#[test]
fn panel_return_twice_keeps_printing_and_other_keys_are_ignored() {
    let ctl = Arc::new(JobControl::new());
    let (r, lines, sim, passes) = run(6, &ctl, |l, _, s| {
        if l.starts_with("pass 1/6:") {
            s.lock().unwrap().press_key(0x79); // LEFT: ignored in a job
        }
        if l.starts_with("pass 2/6:") {
            s.lock().unwrap().press_key(0x7E);
        }
        if l.starts_with("panel RETURN: cancel print?") {
            s.lock().unwrap().press_key(0x7E);
        }
        if l.starts_with("pass 5/6:") {
            s.lock().unwrap().press_key(0x71); // ENTER without the question
        }
    });
    let s = sim.lock().unwrap();
    assert!(r.is_ok(), "{r:?}\n{}", lines.join("\n"));
    assert_eq!(s.passes_done, expected(&passes));
    assert!(lines.iter().any(|l| l == "panel RETURN: printing on"));
    assert!(!ctl.cancel_requested() && !ctl.cancel_prompt());
    assert_eq!(s.key_acks, 4);
    assert_safe(&s, &lines);
    // Nothing moved for the LEFT key: every carriage target in range.
    assert!(s.x_max <= 13_000.0);
}

#[test]
fn panel_cancel_while_paused_and_an_app_dismissal_redraw_the_panel() {
    // Paused, then RETURN + ENTER from the panel: canceled from the pause.
    let ctl = Arc::new(JobControl::new());
    ctl.set_park_after(None);
    let (r, lines, sim, passes) = run(5, &ctl, |l, c, s| {
        if l.starts_with("pass 2/5:") {
            c.pause();
        }
        if l.starts_with("paused after") {
            s.lock().unwrap().press_key(0x7E);
        }
        if l.starts_with("panel RETURN: cancel print?") {
            s.lock().unwrap().press_key(0x71);
        }
    });
    let s = sim.lock().unwrap();
    assert!(matches!(r, Err(PassError::Canceled)), "{r:?}");
    assert_eq!(s.passes_done, expected(&passes[..2]));
    assert_safe(&s, &lines);
    drop(s);
    // The app answers "keep printing": the panel shows the job again.
    let ctl = Arc::new(JobControl::new());
    let (r, lines, sim, _) = run(5, &ctl, |l, c, s| {
        if l.starts_with("pass 1/5:") {
            s.lock().unwrap().press_key(0x7E);
        }
        if l.starts_with("pass 3/5:") {
            assert!(c.cancel_prompt());
            c.dismiss_cancel_prompt();
        }
    });
    let s = sim.lock().unwrap();
    assert!(r.is_ok(), "{r:?}");
    let q = s
        .panel
        .iter()
        .position(|l| l.contains("Cancel print?"))
        .unwrap();
    assert!(
        s.panel[q + 1..].iter().any(|l| l.contains("Print ")),
        "{:?}",
        s.panel
    );
    assert_safe(&s, &lines);
}

/// Flash status `0x40D6` reads 0x02 from power-on until the vendor's start-up
/// runs its flash read (seen live 2026-12-19). We never touch flash, so a job
/// starts in that state, and is refused only while flash is busy (0x11).
#[test]
fn flash_status_after_power_on_does_not_block_a_job_but_busy_does() {
    for (v, ok) in [(0x02u8, true), (0x00, true), (0x11, false)] {
        let (mut p, sim) = sim_printer(13_000);
        sim.lock().unwrap().set(0x40D6, v);
        let passes = job(3);
        let geometry: Vec<Pass> = passes.iter().map(|g| g.0).collect();
        let mut it = passes.clone().into_iter();
        let mut next = || it.next();
        let ctl = JobControl::new();
        let r = p.print_stream_ctl(&geometry, &[202; 3], &mut next, &mut |_| {}, &ctl);
        drop(p);
        assert_eq!(r.is_ok(), ok, "40d6={v:#04x}: {r:?}");
        if !ok {
            let s = sim.lock().unwrap();
            assert!(s.passes_done.is_empty(), "nothing printed while flash busy");
        }
    }
}

// ── print speed (CAPTURE011, CAPTURE012) ────────────────────────────────

/// The dividers of the moves that fired, in order (one per pass).
fn print_dividers(s: &Sim) -> Vec<u32> {
    s.events
        .iter()
        .filter_map(|e| e.split(" div ").nth(1))
        .filter_map(|d| d.trim().parse().ok())
        .filter(|d| opendtf_protocol::pass::PrintSpeed::from_divider(*d).is_some())
        .collect()
}

#[test]
fn every_speed_prints_bidirectionally_with_its_own_print_move_only() {
    for speed in PrintSpeed::ALL {
        let ctl = Arc::new(JobControl::new());
        let (r, lines, sim, passes) = run_at(6, speed, &ctl, |_, _, _| {});
        let s = sim.lock().unwrap();
        assert!(r.is_ok(), "{speed:?}: {r:?}\n{}", lines.join("\n"));
        assert!(s.violations.is_empty(), "{speed:?}: {:?}", s.violations);
        assert_eq!(s.passes_done, expected(&passes), "{speed:?}");
        let div = speed.print_profile().divider;
        assert_eq!(print_dividers(&s), vec![div; 6], "{speed:?}");
        assert_safe(&s, &lines);
    }
}

#[test]
fn two_way_alignment_shifts_only_the_home_ward_passes_in_the_simulator() {
    use opendtf_protocol::pass::HOME_ADJUST_MAX;
    for speed in PrintSpeed::ALL {
        for adj in [-HOME_ADJUST_MAX, -6, 9, HOME_ADJUST_MAX] {
            let passes: Job = job_at(6, speed)
                .into_iter()
                .map(|(mut p, b)| {
                    p.home_adjust = adj;
                    (p, b)
                })
                .collect();
            let plain = job_at(6, speed);
            for ((a, _), (b, _)) in plain.iter().zip(&passes) {
                let shift = if a.direction == Direction::Toward {
                    adj
                } else {
                    0
                };
                assert_eq!(b.fire_start(), a.fire_start() + shift);
            }
            let (mut p, sim) = sim_printer(13_000);
            let ctl = Arc::new(JobControl::new());
            let geometry: Vec<Pass> = passes.iter().map(|g| g.0).collect();
            let mut it = passes.clone().into_iter();
            let mut next = || it.next();
            let mut lines = Vec::new();
            let r = p.print_stream_ctl(
                &geometry,
                &[202; 6],
                &mut next,
                &mut |l| lines.push(l.to_string()),
                &ctl,
            );
            drop(p);
            let s = sim.lock().unwrap();
            assert!(r.is_ok(), "{speed:?} {adj}: {r:?}\n{}", lines.join("\n"));
            assert!(
                s.violations.is_empty(),
                "{speed:?} {adj}: {:?}",
                s.violations
            );
            // The board saw each pass fire exactly where it was armed.
            assert_eq!(s.passes_done, expected(&passes), "{speed:?} {adj}");
            assert_safe(&s, &lines);
        }
    }
}

#[test]
fn every_speed_prints_unidirectionally() {
    for speed in PrintSpeed::ALL {
        let ctl = Arc::new(JobControl::new());
        let (r, lines, sim, passes) = run_uni_at(5, speed, &ctl, None, |_, _, _| {});
        let s = sim.lock().unwrap();
        assert!(r.is_ok(), "{speed:?}: {r:?}\n{}", lines.join("\n"));
        assert!(s.violations.is_empty(), "{speed:?}: {:?}", s.violations);
        assert_eq!(s.passes_done, expected(&passes), "{speed:?}");
        assert_eq!(
            print_dividers(&s),
            vec![speed.print_profile().divider; 5],
            "{speed:?}: the returns keep their own profile"
        );
        assert_safe(&s, &lines);
    }
}

#[test]
fn a_job_mixing_speeds_is_refused_before_anything_moves() {
    let mut passes: Vec<Pass> = job(4).into_iter().map(|g| g.0).collect();
    passes[2].speed = PrintSpeed::Low;
    let limits = opendtf_protocol::motion::Limits {
        min_target: 0,
        max_target: 13_000,
        ..Default::default()
    };
    let r = crate::one_pass::validate_job(&passes, &[202; 4], &limits);
    assert!(
        matches!(r, Err(PassError::Check(ref m)) if m.contains("speed")),
        "{r:?}"
    );
}

// ── head clean during a print (CAPTURE012 §4.2) ─────────────────────────

/// Index in the event log of the clean's start and of every arm.
fn arm_events(s: &Sim) -> Vec<usize> {
    s.events
        .iter()
        .enumerate()
        .filter(|(_, e)| e.starts_with("arm"))
        .map(|(i, _)| i)
        .collect()
}

#[test]
fn a_requested_clean_waits_for_a_home_ward_pass_then_resumes_in_register() {
    let ctl = Arc::new(JobControl::new());
    // Requested during pass 1 (away): done after pass 2 (home-ward).
    let (r, lines, sim, passes) = run(6, &ctl, |l, c, _| {
        if l.starts_with("pass 1/6:") {
            c.request_clean();
        }
    });
    let s = sim.lock().unwrap();
    assert!(r.is_ok(), "{r:?}\n{}", lines.join("\n"));
    assert!(s.violations.is_empty(), "{:?}", s.violations);
    // Every pass printed once, in order, with exactly its own feed: the
    // clean never moved the film.
    assert_eq!(s.passes_done, expected(&passes));
    assert_eq!(s.feeds, vec![202; 6]);
    let i = lines
        .iter()
        .position(|l| l.starts_with("head clean after pass 2/6"))
        .unwrap_or_else(|| panic!("no clean after pass 2\n{}", lines.join("\n")));
    let p2 = lines
        .iter()
        .position(|l| l.starts_with("pass 2/6:"))
        .unwrap();
    let p3 = lines
        .iter()
        .position(|l| l.starts_with("pass 3/6:"))
        .unwrap();
    assert!(p2 < i && i < p3, "the clean sits between passes 2 and 3");
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("head clean done; next pass 3/6"))
    );
    // The clean's four pump runs (300 / 4000 / 8000 / 6000) plus the job's.
    let clean_runs: Vec<u64> = s.pump_runs.iter().copied().filter(|r| *r < 9_000).collect();
    assert!(clean_runs.len() >= 4, "{:?}", s.pump_runs);
    assert!(
        s.pump_runs
            .iter()
            .all(|r| *r <= crate::maint::PUMP_MAX_RUN_MS + 300),
        "{:?}",
        s.pump_runs
    );
    assert!(!ctl.clean_requested(), "the request was used");
    assert_safe(&s, &lines);
}

fn cleans_after(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .filter_map(|l| l.strip_prefix("head clean after pass "))
        .map(|l| l.split(':').next().unwrap_or("").to_string())
        .collect()
}

#[test]
fn the_pass_counter_cleans_on_the_home_side_and_never_after_the_last_pass() {
    let ctl = Arc::new(JobControl::new());
    ctl.set_clean_interval(Some(1));
    let (r, lines, sim, passes) = run(6, &ctl, |_, _, _| {});
    let s = sim.lock().unwrap();
    assert!(r.is_ok(), "{r:?}\n{}", lines.join("\n"));
    assert!(s.violations.is_empty(), "{:?}", s.violations);
    assert_eq!(s.passes_done, expected(&passes));
    assert_eq!(s.feeds, vec![202; 6]);
    // Due after every pass; home-ward passes are 2, 4 and 6; 6 is the last.
    assert_eq!(cleans_after(&lines), ["2/6", "4/6"]);
    // Pass 5 and 6 were printed after the last clean.
    assert_eq!(ctl.passes_since_clean(), 2);
    assert_safe(&s, &lines);
}

#[test]
fn the_counter_runs_across_jobs_and_cleans_when_it_reaches_the_interval() {
    let ctl = Arc::new(JobControl::new());
    ctl.set_clean_interval(Some(800));
    // Like capture 012 job 3: 764 passes before the job.
    ctl.set_passes_since_clean(796);
    let (r, lines, sim, passes) = run(8, &ctl, |_, _, _| {});
    let s = sim.lock().unwrap();
    assert!(r.is_ok(), "{r:?}\n{}", lines.join("\n"));
    assert_eq!(s.passes_done, expected(&passes));
    // 800 is reached after pass 4 (home-ward): clean there, then 4 more.
    assert_eq!(cleans_after(&lines), ["4/8"]);
    assert_eq!(ctl.passes_since_clean(), 4);
    assert_eq!(s.feeds, vec![202; 8], "the film never moved for the clean");
    assert_safe(&s, &lines);
}

#[test]
fn a_due_clean_waits_when_the_job_ends_first_and_carries_over() {
    let ctl = Arc::new(JobControl::new());
    ctl.set_clean_interval(Some(800));
    ctl.set_passes_since_clean(799);
    // Due after pass 1 (away); pass 2 is home-ward but the last.
    let (r, lines, _sim, _) = run(2, &ctl, |_, _, _| {});
    assert!(r.is_ok(), "{r:?}");
    assert!(cleans_after(&lines).is_empty(), "never after the last pass");
    assert_eq!(ctl.passes_since_clean(), 801, "carried into the next job");
    // The next job cleans at its first home-side boundary.
    let (r, lines, _sim, _) = run(4, &ctl, |_, _, _| {});
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(cleans_after(&lines), ["2/4"]);
    assert_eq!(ctl.passes_since_clean(), 2);
}

#[test]
fn a_scheduled_clean_waits_for_a_nearby_gang_sheet_gap() {
    let ctl = Arc::new(JobControl::new());
    ctl.set_clean_interval(Some(1));
    // A longer feed after pass 6 (home-ward): the gap between two items.
    let mut feeds = vec![202; 10];
    feeds[5] = 2_000;
    let (r, lines, sim, passes) = run_feeds(&feeds, PrintSpeed::High, &ctl, |_, _, _| {});
    let s = sim.lock().unwrap();
    assert!(r.is_ok(), "{r:?}\n{}", lines.join("\n"));
    assert_eq!(s.passes_done, expected(&passes));
    // Due from pass 1 on, but passes 2 and 4 wait for the gap after 6; after
    // the clean, the next due one is pass 8 (no gap ahead any more).
    assert_eq!(cleans_after(&lines), ["6/10", "8/10"]);
    assert_safe(&s, &lines);
}

#[test]
fn item_gaps_are_feeds_well_above_the_usual_one() {
    use opendtf_protocol::motion::plan_feed_steps;
    let f = |s| Some(plan_feed_steps(s).unwrap());
    let plans = [f(202), f(202), f(2_000), f(202), f(250), f(1_800)];
    assert_eq!(
        crate::one_pass::item_gaps(&plans),
        [false, false, true, false, false, false],
        "250 is within 1.5x of 202; the last pass is never a gap"
    );
    assert!(crate::one_pass::item_gaps(&[None, None]).iter().all(|g| !g));
}

#[test]
fn unidirectional_cleans_after_the_pass_that_is_due() {
    let ctl = Arc::new(JobControl::new());
    let (r, lines, sim, passes) = run_uni(5, &ctl, None, |l, c, _| {
        if l.starts_with("pass 1/5:") {
            c.request_clean();
        }
    });
    let s = sim.lock().unwrap();
    assert!(r.is_ok(), "{r:?}\n{}", lines.join("\n"));
    assert!(s.violations.is_empty(), "{:?}", s.violations);
    assert_eq!(s.passes_done, expected(&passes));
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("head clean after pass 1/5"))
    );
    assert_safe(&s, &lines);
}

#[test]
fn cancel_during_the_clean_ends_capped_with_the_pump_off() {
    let ctl = Arc::new(JobControl::new());
    let (r, lines, sim, passes) = run(6, &ctl, |l, c, _| {
        if l.starts_with("pass 2/6:") {
            c.request_clean();
        }
        if l.contains("drain") {
            c.cancel();
        }
    });
    let s = sim.lock().unwrap();
    assert!(
        matches!(r, Err(PassError::Canceled)),
        "{r:?}\n{}",
        lines.join("\n")
    );
    assert!(s.violations.is_empty(), "{:?}", s.violations);
    assert_eq!(s.passes_done, expected(&passes[..2]));
    assert!(!s.pump_on());
    assert_safe(&s, &lines);
    let _ = arm_events;
}

#[test]
fn every_speed_resumes_after_a_clean() {
    for speed in [PrintSpeed::Medium, PrintSpeed::Low] {
        let ctl = Arc::new(JobControl::new());
        let (r, lines, sim, passes) = run_at(6, speed, &ctl, |l, c, _| {
            if l.starts_with("pass 2/6:") {
                c.request_clean();
            }
        });
        let s = sim.lock().unwrap();
        assert!(r.is_ok(), "{speed:?}: {r:?}\n{}", lines.join("\n"));
        assert!(s.violations.is_empty(), "{speed:?}: {:?}", s.violations);
        assert_eq!(s.passes_done, expected(&passes), "{speed:?}");
        assert_eq!(print_dividers(&s), vec![speed.print_profile().divider; 6]);
        assert_safe(&s, &lines);
    }
}

// ── the built-in start-up on the simulator (CAPTURE015 edits) ─────────

/// Writes to `addr` in order.
fn writes_to(sim: &SimHandle, addr: u16) -> Vec<u8> {
    let s = sim.lock().unwrap();
    s.writes
        .iter()
        .filter(|w| w.addr == addr)
        .map(|w| w.val)
        .collect()
}

#[test]
fn startup_pulses_410b_read_modify_write_keeping_its_bits() {
    use crate::startup::{RunOptions, builtin, run};
    // 0x00 after a power cycle (capture 005), 0x1E (006, 015); 0x10 and
    // 0xDE never seen there.
    for (before, want) in [
        (0x00, [0x00, 0x4E, 0x0E]),
        (0x1E, [0x1E, 0x5E, 0x1E]),
        (0x10, [0x10, 0x5E, 0x1E]),
        (0xDE, [0x1E, 0x5E, 0x1E]),
    ] {
        let (mut p, sim) = sim_printer(13_000);
        {
            let mut s = sim.lock().unwrap();
            s.set(0x410B, before);
            s.set(0x4009, 0x94);
            s.set(0x40C1, 0x28);
            // 015 read 0x72 here; the vendor writes 0x52 anyway.
            s.set(0x400A, 0x72);
            s.set(0x4A0F, 0x00);
        }
        let r = run(&mut p, &builtin(), RunOptions::builtin(), &mut |_| {})
            .unwrap_or_else(|e| panic!("410B={before:#04x}: {e}"));
        assert_eq!(writes_to(&sim, 0x410B), want, "410B={before:#04x}");
        // The block after the upload: write-backs of what was read, the
        // init state, and the white ink loop on.
        assert_eq!(writes_to(&sim, 0x4009), [0x94]);
        assert_eq!(writes_to(&sim, 0x40C1), [0x28]);
        assert_eq!(writes_to(&sim, 0x4004), [0x01]);
        // Write-back of the 0x00 read (as in 015), then the loop on.
        assert_eq!(writes_to(&sim, 0x4A0F), [0x00, 0x20]);
        assert_eq!(writes_to(&sim, 0x400A), [0x52]);
        assert_eq!(writes_to(&sim, 0x4078), [0x9E]);
        assert!(
            !sim.lock()
                .unwrap()
                .writes
                .iter()
                .any(|w| is_flash(w.addr) || (0x40D0..=0x40DF).contains(&w.addr)),
            "no flash writes"
        );
        let s = sim.lock().unwrap();
        assert!(s.violations.is_empty(), "{:?}", s.violations);
        assert!(!s.pump_on());
        assert!(s.capped_now(), "ends capped");
        assert!(r.timing.cap_confirmed, "{}", r.timing.summary());
    }
}

/// A wire that answers every `0x4A0C` read with 0 (tray never confirmed
/// raised) on top of the simulator.
struct No4a0c(crate::sim_wire::SimWire);
impl crate::Wire for No4a0c {
    fn bulk_out(&mut self, e: u8, d: &[u8], t: Duration) -> Result<(), crate::UsbError> {
        self.0.bulk_out(e, d, t)
    }
    fn bulk_out_end(&mut self, e: u8, d: &[u8], t: Duration) -> Result<(), crate::UsbError> {
        self.0.bulk_out_end(e, d, t)
    }
    fn bulk_in(&mut self, e: u8, m: usize, t: Duration) -> Result<Vec<u8>, crate::UsbError> {
        let mut r = self.0.bulk_in(e, m, t)?;
        if r.len() == 4 && r[1] == 0x0C && r[2] == 0x4A {
            r[0] = 0;
        }
        Ok(r)
    }
    fn control(&mut self, s: [u8; 8], d: &[u8], t: Duration) -> Result<Vec<u8>, crate::UsbError> {
        self.0.control(s, d, t)
    }
    fn sleep(&mut self, d: Duration) {
        self.0.sleep(d)
    }
    fn now(&self) -> Duration {
        self.0.now()
    }
}

#[test]
fn the_confirmed_cap_never_waits_longer_than_the_fixed_one() {
    use crate::one_pass::{CAP_WAIT_MS, CapEnd};
    // Confirmed: ends when the tray-up is done (the simulated tray takes
    // well under the fixed wait).
    let (mut p, sim) = sim_printer(13_000);
    p.tray_down().unwrap();
    let trigger = |sim: &SimHandle| {
        let s = sim.lock().unwrap();
        s.writes
            .iter()
            .rev()
            .find(|w| w.addr == 0x4054)
            .map(|w| w.t)
            .unwrap()
    };
    let end = p.cap_confirmed().unwrap();
    let CapEnd::Confirmed(d) = end else {
        panic!("{end:?}")
    };
    assert!(d < Duration::from_millis(CAP_WAIT_MS), "{d:?}");
    let t0 = trigger(&sim);
    {
        let s = sim.lock().unwrap();
        assert!(s.capped_now());
        assert!(s.t - t0 < CAP_WAIT_MS, "{} ms", s.t - t0);
    }
    // Not confirmed: waits exactly as long as the fixed cap, no longer.
    let sim2: SimHandle = Arc::new(std::sync::Mutex::new(Sim::printing(13_000)));
    let mut p = Printer::with_wire(
        Box::new(No4a0c(crate::sim_wire::SimWire::new(sim2.clone()))),
        opendtf_protocol::motion::print_limits(13_000),
    );
    p.tray_down().unwrap();
    // A tray that never reads off its sensor after the wait: the station
    // didn't rise, so it is latched (after waiting no longer than the
    // fixed cap).
    let r = p.cap_confirmed();
    assert!(r.is_err() && crate::station::fault().is_some(), "{r:?}");
    crate::station::clear_fault();
    let t_conf = {
        let t0 = trigger(&sim2);
        sim2.lock().unwrap().t - t0
    };
    // The fixed cap, on the same board.
    let sim3: SimHandle = Arc::new(std::sync::Mutex::new(Sim::printing(13_000)));
    let mut p = Printer::with_wire(
        Box::new(crate::sim_wire::SimWire::new(sim3.clone())),
        opendtf_protocol::motion::print_limits(13_000),
    );
    p.tray_down().unwrap();
    p.cap().unwrap();
    let t_fixed = {
        let t0 = trigger(&sim3);
        sim3.lock().unwrap().t - t0
    };
    // (+ the two reads that check the station after the wait.)
    assert!(
        t_conf <= t_fixed + 5,
        "confirmed {t_conf} ms, fixed {t_fixed} ms"
    );
    assert!(
        t_conf + 100 >= CAP_WAIT_MS,
        "fell back to the fixed wait: {t_conf} ms"
    );
    assert!(sim2.lock().unwrap().capped_now());
}

fn digest(s: &Sim) -> u64 {
    crate::maint::tests::writes_digest(&s.writes)
}

fn pro_digests() -> (u64, u64) {
    let ctl = Arc::new(JobControl::new());
    let (r, _, sim, _) = run(6, &ctl, |_, _, _| {});
    assert!(r.is_ok());
    let high = digest(&sim.lock().unwrap());
    let ctl = Arc::new(JobControl::new());
    let (r, _, sim, _) = run_at(4, PrintSpeed::Medium, &ctl, |_, _, _| {});
    assert!(r.is_ok());
    (high, digest(&sim.lock().unwrap()))
}

/// With every reposition made, a Pro job sends exactly what 1.8.3 sent:
/// skipping repositions is the only change to the Pro's job writes.
#[test]
fn a_pro_job_sends_exactly_what_1_8_3_sent() {
    ALWAYS_REPOSITION.with(|c| c.set(true));
    let (high, medium) = pro_digests();
    ALWAYS_REPOSITION.with(|c| c.set(false));
    // Digests of 1.8.3 (main b2bf3f8), same jobs.
    assert_eq!(
        (high, medium),
        (0xe73b_0056_3ede_65ce, 0x5183_b181_92c9_b5cd),
        "the Pro's job writes changed: {high:#x} {medium:#x}"
    );
    // And as 1.11 sends it (repositions skipped where the run-up suffices).
    let (high, medium) = pro_digests();
    assert_eq!(
        (high, medium),
        (PRO_DIGESTS_1_11.0, PRO_DIGESTS_1_11.1),
        "the Pro's 1.11 job writes changed: {high:#x} {medium:#x}"
    );
}

/// The original M1630 job's digest: 1.11 was 0xa88f_c207_7cee_8273; its
/// profile's own home-ward fire bias (571, Wellprint's, was the Pro's 574 /
/// 572 / 570) moves every home-ward fire start 1 count in, and the white
/// circulation stays off at the end (its profile, as Wellprint), and
/// Wellprint's job moves: the tray held at 1000, a 4 s spit, its pre-roll and
/// end-of-job return moves (ben-r5).
const ORIGINAL_DIGEST_1_11: u64 = 0x0b4e_495c_cf37_c5c6;

/// The same jobs' digests with 1.11's skipped repositions.
const PRO_DIGESTS_1_11: (u64, u64) = (0x9433_31fa_1c64_5edb, 0x190f_e2ad_1c94_0d90);

#[test]
fn an_original_job_uses_its_own_print_move_overrun_and_pump_bit() {
    use opendtf_protocol::model::PrinterModel;
    // The original M1630's print move and overrun, as its profile has them
    // (Wellprint's capture).
    const ORIGINAL_PRINT_PROFILE: opendtf_protocol::motion::Profile =
        opendtf_protocol::motion::Profile {
            table_len: 3202,
            divider: 22_717_570,
        };
    const ORIGINAL_OVERRUN: i32 = 1_700;
    let (mut p, sim) = sim_printer(13_600);
    p.set_model(PrinterModel::Original);
    sim.lock().unwrap().model = PrinterModel::Original;
    // The job's passes come from a Pro-made source: the printer's model wins.
    let passes = job(4);
    let geometry: Vec<Pass> = passes.iter().map(|g| g.0).collect();
    let mut it = passes.clone().into_iter();
    let mut next = || it.next();
    let mut lines = Vec::new();
    let ctl = JobControl::new();
    let r = p.print_stream_ctl(
        &geometry,
        &[202; 4],
        &mut next,
        &mut |l| lines.push(l.to_string()),
        &ctl,
    );
    drop(p);
    let s = sim.lock().unwrap();
    assert!(r.is_ok(), "{r:?}\n{}", lines.join("\n"));
    assert!(s.violations.is_empty(), "{:#?}", s.violations);
    assert_safe(&s, &lines);
    // Every print move used the original's profile.
    let print_moves: Vec<&String> = s
        .events
        .iter()
        .filter(|e| e.contains(&format!("tab {}", ORIGINAL_PRINT_PROFILE.table_len)))
        .collect();
    assert_eq!(print_moves.len(), 4, "{:#?}", s.events);
    assert!(
        print_moves
            .iter()
            .all(|e| e.contains(&format!("div {}", ORIGINAL_PRINT_PROFILE.divider)))
    );
    // No Pro print move (only the slow positioning profile may use table 1600).
    for d in opendtf_protocol::pass::PRINT_DIVIDERS {
        assert!(!s.events.iter().any(|e| e.contains(&format!("div {d}"))));
    }
    // The pump only ever with bit 3.
    assert!(
        s.writes
            .iter()
            .filter(|w| w.addr == 0x401E)
            .all(|w| w.val == 0 || w.val == 0x08)
    );
    // The carriage reached the wider overrun on the first away pass.
    let g0 = geometry[0].with_model(PrinterModel::Original);
    assert!(
        s.x_max >= g0.run_out() as f64 - 30.0,
        "{} vs {}",
        s.x_max,
        g0.run_out()
    );
    assert_eq!(g0.run_out() - g0.fire_end(), ORIGINAL_OVERRUN);
}

#[test]
fn the_original_refuses_to_cut_before_anything_moves() {
    let (mut p, sim) = sim_printer(13_000);
    p.set_model(opendtf_protocol::model::PrinterModel::Original);
    sim.lock().unwrap().model = opendtf_protocol::model::PrinterModel::Original;
    let before = sim.lock().unwrap().writes.len();
    let ctl = JobControl::new();
    let r = p.cut(&mut |_| {}, &ctl);
    assert!(r.is_err());
    assert!(format!("{}", r.unwrap_err()).contains("by hand"));
    let s = sim.lock().unwrap();
    assert!(
        s.writes[before..]
            .iter()
            .all(|w| w.addr != 0x401E || w.val == 0),
        "no cutter write"
    );
    assert!(s.violations.is_empty(), "{:#?}", s.violations);
}

/// An original M1630 job's writes, pinned. 1.8.5 (main cb80d4d) sent
/// 0x4479_113a_2678_4e5d; 1.11 fires 720 counts further out (the profile's
/// origin offset: Wellprint's 92 mm) and skips repositions where the run-up
/// suffices, so the digest is new. The geometry tests check both changes.
#[test]
fn an_original_job_sends_exactly_what_1_8_5_sent() {
    use opendtf_protocol::model::PrinterModel;
    let (mut p, sim) = sim_printer(13_600);
    p.set_model(PrinterModel::Original);
    sim.lock().unwrap().model = PrinterModel::Original;
    let passes = job(4);
    let geometry: Vec<Pass> = passes.iter().map(|g| g.0).collect();
    let mut it = passes.clone().into_iter();
    let mut next = || it.next();
    let ctl = JobControl::new();
    let r = p.print_stream_ctl(&geometry, &[202; 4], &mut next, &mut |_| {}, &ctl);
    drop(p);
    assert!(r.is_ok());
    assert_eq!(digest(&sim.lock().unwrap()), ORIGINAL_DIGEST_1_11);
}

/// A shaped two-way job: each pass's window sized to its own ink (a design
/// that widens and narrows), as the weave makes them.
fn shaped_job(model: opendtf_protocol::model::PrinterModel, n: usize) -> Job {
    (0..n)
        .map(|k| {
            let x0 = (k as u32 * 137) % 900;
            let p = Pass {
                x0,
                x1: x0 + 1_500 + (k as u32 * 613) % 3_500,
                direction: if k % 2 == 0 {
                    Direction::Away
                } else {
                    Direction::Toward
                },
                origin: DEFAULT_ORIGIN,
                speed: PrintSpeed::High,
                home_adjust: 0,
                model,
            };
            let b = p.empty_buffer();
            (p, b)
        })
        .collect()
}

/// Run a shaped job; (repositions, simulated job time in ms).
fn shaped_run(model: opendtf_protocol::model::PrinterModel, always: bool) -> (usize, u64) {
    let travel = 13_600;
    let (mut p, sim) = sim_printer(travel);
    p.set_model(model);
    sim.lock().unwrap().model = model;
    p.always_reposition = always;
    let passes = shaped_job(model, 24);
    let geometry: Vec<Pass> = passes.iter().map(|g| g.0).collect();
    let mut it = passes.clone().into_iter();
    let mut next = || it.next();
    let mut lines = Vec::new();
    let ctl = JobControl::new();
    let t0 = sim.lock().unwrap().t;
    let r = p.print_stream_ctl(
        &geometry,
        &[202; 24],
        &mut next,
        &mut |l| lines.push(l.to_string()),
        &ctl,
    );
    drop(p);
    assert!(r.is_ok(), "{r:?}\n{}", lines.join("\n"));
    let s = sim.lock().unwrap();
    assert!(s.violations.is_empty(), "{:#?}", s.violations);
    let pass_lines: Vec<&String> = lines.iter().filter(|l| l.starts_with("pass ")).collect();
    assert_eq!(pass_lines.len(), 24);
    let yes = pass_lines
        .iter()
        .filter(|l| l.contains("repositioned yes"))
        .count();
    assert_eq!(
        yes + pass_lines
            .iter()
            .filter(|l| l.contains("repositioned no"))
            .count(),
        24,
        "every pass line says whether it repositioned"
    );
    (yes, s.t - t0)
}

/// Skipping the reposition when the carriage already has the run-up: fewer
/// slow moves and a shorter job, on both printers, with every pass still
/// firing its whole window in place (the simulator checks each one).
#[test]
fn passes_skip_the_reposition_when_the_run_up_suffices() {
    use opendtf_protocol::model::PrinterModel;
    for model in [PrinterModel::Pro, PrinterModel::Original] {
        let (before, t_before) = shaped_run(model, true);
        let (after, t_after) = shaped_run(model, false);
        eprintln!(
            "{model:?}: repositions {before} -> {after} of 24 passes; job {:.1} s -> {:.1} s \
             ({:.0} ms a pass saved)",
            t_before as f64 / 1e3,
            t_after as f64 / 1e3,
            (t_before - t_after) as f64 / 24.0
        );
        assert!(after < before, "{model:?}: {before} -> {after}");
        assert!(t_after < t_before, "{model:?}: {t_before} -> {t_after} ms");
    }
}

/// An original M1630 job whose first pass prints far out, home-ward (Ben's
/// sheet, r6b: a small block on the far side; with the top printed first,
/// a design far out at the top does the same at the start of a job): pass
/// 0's pre-roll at 8 077, reached by a positioning move from home.
fn far_job() -> Job {
    use opendtf_protocol::model::PrinterModel;
    (0..4)
        .map(|k| {
            let mut p = Pass {
                x0: 0,
                x1: 400,
                // The first pass prints home-ward:
                // the carriage has to go out to its pre-roll first.
                direction: if k % 2 == 0 {
                    Direction::Toward
                } else {
                    Direction::Away
                },
                origin: DEFAULT_ORIGIN,
                speed: PrintSpeed::High,
                home_adjust: 0,
                model: PrinterModel::Original,
            };
            if k == 0 {
                let shift = 8_077 - p.pre_roll();
                p.x0 = (p.x0 as i32 + shift) as u32;
                p.x1 = (p.x1 as i32 + shift) as u32;
                assert_eq!(p.pre_roll(), 8_077);
            }
            let b = p.empty_buffer();
            (p, b)
        })
        .collect()
}

/// Run [`far_job`] on a simulated original whose long pre-roll moves stop
/// `short` of their length (as Ben's did); `hops`: 1.12.8's hops, else one
/// move as 1.12.6.
/// A run's result, its log lines and every write.
type Ran = (Result<(), PassError>, Vec<String>, Vec<(u16, u8)>);

fn run_far(short: f64, hops: bool) -> Ran {
    run_original(far_job(), short, hops)
}

fn run_original(passes: Job, short: f64, hops: bool) -> Ran {
    run_original_with(passes, short, None, hops)
}

/// [`run_original`], with the print setting's moves longer than `steps`
/// also stopping `short` of their length: `print_short = Some((steps, short))`.
fn run_original_with(passes: Job, short: f64, print_short: Option<(f64, f64)>, hops: bool) -> Ran {
    use opendtf_protocol::model::PrinterModel;
    let geometry: Vec<Pass> = passes.iter().map(|g| g.0).collect();
    let (mut p, sim) = sim_printer(13_600);
    p.set_model(PrinterModel::Original);
    p.no_preroll_hops = !hops;
    {
        let mut s = sim.lock().unwrap();
        s.model = PrinterModel::Original;
        // Wellprint's longest move on this profile was 3 055 steps.
        s.short_long_moves = Some((13_649_728, 3_100.0, short));
        s.short_long_moves_2 = print_short.map(|(steps, short)| (22_717_570, steps, short));
    }
    let mut it = passes.into_iter();
    let mut lines = Vec::new();
    let r = p.print_stream_ctl(
        &geometry,
        &vec![202; geometry.len()],
        &mut || it.next(),
        &mut |l| lines.push(l.to_string()),
        &JobControl::new(),
    );
    drop(p);
    let s = sim.lock().unwrap();
    assert!(s.violations.is_empty(), "{:#?}", s.violations);
    (r, lines, s.writes.iter().map(|w| (w.addr, w.val)).collect())
}

/// Ben's test chart (r7, 1.13.0): an away pass ends at 11 789 and the next,
/// home-ward pass's window is a little wider, so its pre-roll (12 069) is
/// 280 counts further out. The original doesn't run a move that short on
/// the pre-roll setting: the carriage stayed at 11 789 and the job stopped
/// ("carriage at 11789 but commanded 12069"). The pre-roll now goes 900
/// counts out (more run-up), and the job prints.
#[test]
fn a_short_pre_roll_move_on_the_original_goes_far_enough_to_run() {
    use opendtf_protocol::model::PrinterModel;
    let mk = |x0: u32, x1: u32, direction| Pass {
        x0,
        x1,
        direction,
        origin: margin_mm_to_origin(92.0),
        speed: PrintSpeed::High,
        home_adjust: 0,
        model: PrinterModel::Original,
    };
    let mut a = mk(1_266, 7_000, Direction::Away);
    // Away run-out at 11 789.
    let shift = 11_789 - a.run_out();
    a.x1 = (a.x1 as i32 + shift) as u32;
    assert_eq!(a.run_out(), 11_789);
    let mut b = mk(1_266, a.x1, Direction::Toward);
    let shift = 12_069 - b.pre_roll();
    b.x1 = (b.x1 as i32 + shift) as u32;
    assert_eq!(b.pre_roll(), 12_069);
    let passes: Job = [a, b, a, b]
        .into_iter()
        .map(|p| {
            let buf = p.empty_buffer();
            (p, buf)
        })
        .collect();
    let run = |min: bool| {
        let geometry: Vec<Pass> = passes.iter().map(|g| g.0).collect();
        let (mut p, sim) = sim_printer(13_900);
        p.set_model(PrinterModel::Original);
        {
            let mut s = sim.lock().unwrap();
            s.model = PrinterModel::Original;
            // 280 counts = 527 steps never ran; Wellprint's shortest
            // pre-roll move (1 690 steps) did.
            s.dead_short_moves = Some((13_649_728, 1_000.0));
        }
        if !min {
            p.no_preroll_min = true;
        }
        let mut it = passes.clone().into_iter();
        let mut lines = Vec::new();
        let r = p.print_stream_ctl(
            &geometry,
            &vec![202; geometry.len()],
            &mut || it.next(),
            &mut |l| lines.push(l.to_string()),
            &JobControl::new(),
        );
        drop(p);
        let s = sim.lock().unwrap();
        assert!(s.violations.is_empty(), "{:#?}", s.violations);
        (r, lines)
    };
    // 1.13.0: stops like Ben's printer.
    let (r, lines) = run(false);
    let e = format!("{r:?}");
    assert!(
        e.contains("carriage at 11789 but commanded 12069"),
        "{e}\n{}",
        lines.join("\n")
    );
    // Now: the pre-roll goes 900 counts out and the job prints.
    let (r, lines) = run(true);
    assert!(r.is_ok(), "{r:?}\n{}", lines.join("\n"));
    assert!(
        lines
            .iter()
            .any(|l| l == "pre-roll for pass 2: 12069 -> 12689 (moves of at least 900 counts)"),
        "{}",
        lines.join("\n")
    );
}

/// A job like Ben's 100-pass one that printed (full-width passes from the
/// home side, window 3157..11644, never repositioned) sends exactly the
/// same writes with the hops as without.
#[test]
fn full_width_original_jobs_are_unchanged_by_the_hops() {
    use opendtf_protocol::model::PrinterModel;
    let job = || -> Job {
        (0..6)
            .map(|k| {
                let mut p = Pass {
                    x0: 0,
                    x1: 7_900,
                    direction: if k % 2 == 0 {
                        Direction::Away
                    } else {
                        Direction::Toward
                    },
                    origin: DEFAULT_ORIGIN,
                    speed: PrintSpeed::High,
                    home_adjust: 0,
                    model: PrinterModel::Original,
                };
                // The away pass's window starts at 3157 (Ben's); the home-ward
                // ones cover the same columns.
                let away = Pass {
                    direction: Direction::Away,
                    ..p
                };
                let shift = 3_157 - away.fire_start();
                p.x0 = (p.x0 as i32 + shift) as u32;
                p.x1 = (p.x1 as i32 + shift) as u32;
                let b = p.empty_buffer();
                (p, b)
            })
            .collect()
    };
    let (a, la, wa) = run_original(job(), 0.0, true);
    let (b, _, wb) = run_original(job(), 0.0, false);
    assert!(a.is_ok() && b.is_ok(), "{a:?} {b:?}\n{}", la.join("\n"));
    assert!(la.iter().all(|l| !l.contains("hops")));
    assert_eq!(wa, wb);
}

/// Ben's three runs (r6b, 2026-12-28 19:03–19:05Z): one ~8 000-count move to
/// the first pre-roll stopped at 7 800, 7 773 and 7 760 instead of 8 077, and
/// the next move's check stopped the job. With hops of at most 1 000 counts,
/// each checked on arrival, the same printer prints the job.
#[test]
fn a_far_first_pre_roll_on_the_original_goes_in_checked_hops() {
    for stop in [7_800.0, 7_773.0, 7_760.0] {
        let short = (8_077.0 - stop) / 8_077.0;
        let (r, lines, _) = run_far(short, false);
        let e = format!("{r:?}");
        assert!(
            e.contains("but commanded 8077: stopping"),
            "1.12.6 behavior should stop like Ben's: {e}\n{}",
            lines.join("\n")
        );
        let at: f64 = e
            .split("carriage at ")
            .nth(1)
            .and_then(|r| r.split(' ').next()?.parse().ok())
            .unwrap();
        assert!((at - stop).abs() <= 30.0, "stopped at {at}, Ben's {stop}");
        let (r, lines, _) = run_far(short, true);
        assert!(r.is_ok(), "{r:?}\n{}", lines.join("\n"));
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("pre-roll 8077 reached in")),
            "{}",
            lines.join("\n")
        );
    }
}

/// Ben's sheet (r6b) on 1.12.9+: the ~8 000-count move to the first
/// pre-roll goes in ONE move on the print setting (Wellprint moves ~11 900
/// counts on it every pass), checked on arrival; no hops, no jerks. The
/// pre-roll setting still stops short as Ben's did, and is not used.
#[test]
fn a_far_first_pre_roll_on_the_original_is_one_print_setting_move() {
    for stop in [7_800.0, 7_773.0, 7_760.0] {
        let short = (8_077.0 - stop) / 8_077.0;
        let (r, lines, _) = run_far(short, true);
        assert!(r.is_ok(), "{r:?}\n{}", lines.join("\n"));
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("pre-roll 8077 reached in one move")),
            "{}",
            lines.join("\n")
        );
        assert!(
            !lines
                .iter()
                .any(|l| l.starts_with("pre-roll 8077") && l.contains("hops")),
            "{}",
            lines.join("\n")
        );
        // A move under long_move_min_counts (7 500; pass 2's ~2 400 counts back)
        // keeps its hops, its pre-roll moved back so no hop is under 900
        // counts (preroll_min_counts; ben-r7).
        assert!(
            lines
                .iter()
                .any(|l| l == "pre-roll for pass 2: 1276 -> 814 (moves of at least 900 counts)"),
            "{}",
            lines.join("\n")
        );
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("pre-roll 814 reached in 3 hops")),
            "{}",
            lines.join("\n")
        );
    }
}

/// If the one long move comes up short too (here 3.5 %, like the pre-roll
/// setting's), the job finishes the way in checked hops from where the
/// carriage stopped and prints.
#[test]
fn a_short_long_move_falls_back_to_checked_hops() {
    let (r, lines, _) = run_original_with(far_job(), 0.035, Some((12_000.0, 0.035)), true);
    assert!(r.is_ok(), "{r:?}\n{}", lines.join("\n"));
    assert!(
        lines
            .iter()
            .any(|l| l.contains("one move stopped at") && l.contains("finishing in hops")),
        "{}",
        lines.join("\n")
    );
    // The ~280 counts left after the short move would be a move the
    // original doesn't run (ben-r7): the hop goes 900 counts instead.
    let moved = lines
        .iter()
        .find(|l| l.starts_with("pre-roll 8077 moved to"))
        .unwrap_or_else(|| panic!("{}", lines.join("\n")));
    let to: i32 = moved
        .trim_end_matches(" for a long enough move")
        .rsplit(' ')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!(to > 8_077, "{moved}");
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with(&format!("pre-roll {to} reached in")) && l.contains("hops")),
        "{}",
        lines.join("\n")
    );
}

/// The printer connection refuses any write to the flash (0x40D0–0x40DF,
/// 0x5000–0x5FFF) before anything is sent: the whole batch is dropped.
#[test]
fn printer_write_refuses_flash_and_sends_nothing() {
    for a in [0x40D0u16, 0x40D6, 0x40DF, 0x5000, 0x5A5A, 0x5FFF] {
        let (mut p, sim) = sim_printer(13_600);
        let before = sim.lock().unwrap().writes.len();
        let e = p.write(&[(0x4A0F, 0x00), (a, 0x01)]).unwrap_err();
        assert!(
            matches!(e, crate::printer::PrinterError::Flash(x) if x == a),
            "{e}"
        );
        assert!(e.to_string().contains("flash"), "{e}");
        assert_eq!(
            sim.lock().unwrap().writes.len(),
            before,
            "{a:#06x}: something went out"
        );
    }
    // Next to them: allowed.
    let (mut p, sim) = sim_printer(13_600);
    p.write(&[(0x40CF, 0), (0x40E0, 0x10), (0x4FFF, 0), (0x6000, 0)])
        .unwrap();
    assert!(sim.lock().unwrap().writes.len() >= 4);
}

/// A normal job on both models still prints with the guard in place (no
/// path writes the flash).
#[test]
fn a_normal_job_never_touches_the_flash_guard() {
    let (r, lines, w) = run_original(far_job(), 0.0, true);
    assert!(r.is_ok(), "{r:?}\n{}", lines.join("\n"));
    assert!(w.iter().all(|&(a, _)| !opendtf_protocol::regs::is_flash(a)));
}

/// A latched station fault stops the start-up and a job's cap before they
/// move anything (a power cycle doesn't clear it; only the user's retry).
#[test]
fn a_latched_station_blocks_the_start_up_and_the_cap() {
    crate::station::clear_fault();
    crate::station::set_fault("clean: tray up 1550 (test)");
    let (mut p, sim) = crate::sim_wire::sim_printer(13_000);
    let r = crate::startup::run(
        &mut p,
        &crate::startup::builtin(),
        crate::startup::RunOptions::builtin(),
        &mut |_| {},
    );
    assert!(
        r.as_ref()
            .is_err_and(|e| e.to_string().contains("cleaning station")),
        "{r:?}"
    );
    assert!(p.cap().is_err());
    assert!(p.tray_down().is_err());
    assert!(
        !sim.lock()
            .unwrap()
            .events
            .iter()
            .any(|e| e.starts_with("tray")),
        "nothing moved"
    );
    crate::station::clear_fault();
    p.tray_down().unwrap();
    p.cap().unwrap();
}
