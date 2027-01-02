//! Maintenance tests: everything runs on the simulator ([`super::sim`]); no
//! test opens USB.

use super::sim::{Rec, Sim};
use super::*;

fn run_clean(sim: &mut Sim) -> (R<()>, Vec<String>) {
    let mut lines = Vec::new();
    let r = clean(sim, &mut |l: &str| lines.push(l.to_string()));
    (r, lines)
}

/// Events without timings and panel lines.
fn motions(sim: &Sim) -> Vec<String> {
    sim.events
        .iter()
        .filter(|e| !e.starts_with("panel"))
        .map(|e| match e.split_once(" (") {
            Some((a, _)) if a == "pump off" => a.to_string(),
            _ => e.clone(),
        })
        .collect()
}

/// Invariants every run must keep, whatever happened.
fn assert_safe(sim: &Sim) {
    assert!(
        sim.violations.is_empty(),
        "violations: {:#?}",
        sim.violations
    );
    assert!(!sim.pump_on(), "pump left on");
    assert!(
        sim.max_tray <= TRAY_MAX as f64,
        "tray reached {}",
        sim.max_tray
    );
    assert!(
        sim.writes.iter().all(|w| !is_flash(w.addr)),
        "flash written"
    );
    assert!(
        sim.writes
            .iter()
            .all(|w| w.addr != 0x400A && w.addr != 0x40E0),
        "fire enable written"
    );
    for r in &sim.pump_runs {
        assert!(*r <= PUMP_MAX_RUN_MS + PUMP_OVERRUN_MS, "pump run {r} ms");
    }
    assert!(
        sim.pump_total() <= PUMP_MAX_TOTAL_MS,
        "pump total {}",
        sim.pump_total()
    );
    assert!(
        sim.x_min >= -40.0 && sim.x_max <= crate::maint::x_range(sim.model).1 as f64,
        "x {}..{}",
        sim.x_min,
        sim.x_max
    );
}

/// `n` writes from index `i`, as (addr, val).
fn from(sim: &Sim, i: usize, n: usize) -> Vec<(u16, u8)> {
    sim.writes[i..i + n]
        .iter()
        .map(|r| (r.addr, r.val))
        .collect()
}

fn find(sim: &Sim, start: usize, w: (u16, u8)) -> usize {
    start
        + sim.writes[start..]
            .iter()
            .position(|r| (r.addr, r.val) == w)
            .unwrap_or_else(|| panic!("{w:02x?} not written after {start}"))
}

fn le4(base: u16, v: u32) -> Vec<(u16, u8)> {
    v.to_le_bytes()
        .iter()
        .enumerate()
        .map(|(i, b)| (base + i as u16, *b))
        .collect()
}

fn seek(len: u32) -> Vec<(u16, u8)> {
    let mut w = vec![(0x4050, 0x90), (0x4051, 0x01)];
    w.extend(le4(0x405C, 85_667_973));
    w.extend(le4(0x4054, len));
    w
}

#[test]
fn clean_runs_the_vendor_phases_in_order() {
    let mut sim = Sim::capped();
    let (r, lines) = run_clean(&mut sim);
    r.unwrap_or_else(|e| panic!("{e}\n{}", lines.join("\n")));
    assert_safe(&sim);
    assert!(sim.capped_now(), "not capped at the end");
    // Carriage 2 → ≈1561 → ≈3404 → home (−9 settles: no correction).
    let at = lines
        .iter()
        .filter_map(|l| l.strip_prefix("carriage at "))
        .nth(1)
        .unwrap()
        .parse::<i32>()
        .unwrap();
    let steps_home = (1.8829f64 * at as f64).floor() as u32;
    let want: Vec<String> = vec![
        "idle motor 00".to_string(),
        "pump on".into(),
        "pump off".into(),
        "tray down 3600".into(),
        "x away 2935 tab 400".into(),
        "tray up 1550".into(),
        "x away 3470 tab 400".into(),
        "tray down 3600".into(),
        format!("x home {steps_home} tab 400"),
        "pump on".into(),
        "pump off".into(),
        "tray up 2000".into(),
        "pump on".into(),
        "head block DE".into(),
        "head block left (5E)".into(),
        "pump off".into(),
        "tray down 3600".into(),
        "pump on".into(),
        "pump off".into(),
        "idle motor 20".into(),
        "tray up 3350".into(),
    ];
    assert_eq!(motions(&sim), want);
    // Pump runs 300 / 4000 / 8000 / 6000 ms (+ a few ms of writes).
    let runs = &sim.pump_runs;
    assert_eq!(runs.len(), 4);
    for (got, want) in runs.iter().zip([300u64, 4_000, 8_000, 6_000]) {
        assert!(
            (want..=want + 100).contains(got),
            "pump {got} ms, want {want}"
        );
    }
    assert!(sim.pump_total() <= 18_500);
    // Panel progress, as Colorbox.
    for p in [
        "12.50%", "25.00%", "37.50%", "50.00%", "62.50%", "75.00%", "87.50%", "100.00%",
    ] {
        assert!(
            sim.panel.contains(&format!("Clean... | {p}")),
            "panel {p} missing: {:?}",
            sim.panel
        );
    }
    assert!(sim.panel.iter().any(|p| p.starts_with("Move Tray")));
    let pct: Vec<f32> = lines.iter().filter_map(|l| progress_percent(l)).collect();
    assert_eq!(pct.first(), Some(&0.0));
    assert_eq!(pct.last(), Some(&100.0));
}

#[test]
fn restores_use_the_users_circulation_timing_and_leave_the_stir_alone() {
    let t = WhiteTiming {
        loop_every_min: 600,
        loop_for_s: 90,
        stir_every_min: 20,
        stir_for_s: 45,
    };
    let mut sim = Sim::capped();
    sim.white_ink = t;
    let (r, lines) = run_clean(&mut sim);
    r.unwrap();
    let i = find(&sim, 0, (0x4A0F, 0x20));
    assert_eq!(from(&sim, i, 5), t.loop_on().to_vec());
    assert!(lines.iter().any(|l| l.contains("4078..7B = 58 02 5A 00")));
    // As the vendor does: the loop only, the stir set is not rewritten.
    assert!(
        !sim.writes
            .iter()
            .any(|w| (0x40C3..=0x40C6).contains(&w.addr))
    );
    // A cut, load ink and the loop restart use it too.
    for run in [
        |s: &mut Sim| load_ink(s, &mut |_| {}),
        |s: &mut Sim| white_loop_restart(s, &mut |_| {}),
    ] {
        let mut sim = Sim::capped();
        sim.white_ink = t;
        run(&mut sim).unwrap();
        let i = find(&sim, 0, (0x4A0F, 0x20));
        assert_eq!(from(&sim, i, 5), t.loop_on().to_vec());
    }
}

#[test]
fn white_timing_set_writes_the_stir_then_the_loop() {
    let t = WhiteTiming {
        loop_every_min: 1440,
        loop_for_s: 120,
        stir_every_min: 1,
        stir_for_s: 10,
    };
    let mut sim = Sim::capped();
    white_timing_set(&mut sim, t, &mut |_| {}).unwrap();
    let i = find(&sim, 0, (0x40C3, 1));
    assert_eq!(from(&sim, i, 4), t.stir().to_vec());
    let i = find(&sim, i, (0x4A0F, 0x20));
    assert_eq!(from(&sim, i, 5), t.loop_on().to_vec());
    assert!(sim.events.iter().all(|e| !e.contains("pump on")));
    // Out of range: refused, nothing written.
    let mut sim = Sim::capped();
    let bad = WhiteTiming {
        stir_for_s: 200,
        ..t
    };
    assert!(white_timing_set(&mut sim, bad, &mut |_| {}).is_err());
    assert!(sim.writes.is_empty());
}

#[test]
fn clean_write_sequences_match_the_spec() {
    let mut sim = Sim::capped();
    run_clean(&mut sim).0.unwrap();
    // Pump on / off.
    let on = find(&sim, 0, (0x401E, 0x02));
    assert_eq!(from(&sim, on, 2), vec![(0x401E, 0x02), (0x401F, 0x00)]);
    let off = find(&sim, on, (0x401E, 0x00));
    assert_eq!(from(&sim, off, 2), vec![(0x401E, 0x00), (0x401F, 0x00)]);
    // Idle motor stop / restore, verbatim.
    let i = find(&sim, 0, (0x4A0F, 0x00));
    assert_eq!(
        from(&sim, i, 5),
        vec![
            (0x4A0F, 0),
            (0x4078, 0),
            (0x407B, 0),
            (0x4079, 0),
            (0x407A, 0)
        ]
    );
    let i = find(&sim, i, (0x4A0F, 0x20));
    assert_eq!(
        from(&sim, i, 5),
        vec![
            (0x4A0F, 0x20),
            (0x4078, 0x9E),
            (0x407B, 0x05),
            (0x4079, 0x3C),
            (0x407A, 0x00)
        ]
    );
    // First tray down (from capped, 400B leftover C0).
    let d = find(&sim, 0, (0x40C0, 0x38));
    let mut want = vec![(0x400B, 0xC0)];
    want.extend(seek(3600));
    want.extend([
        (0x40C0, 0x38),
        (0x400B, 0xC4),
        (0x400B, 0xC1),
        (0x400B, 0xC0),
    ]);
    assert_eq!(from(&sim, d - 11, 15), want);
    // Carriage to the wipe start: 400B=40, 4AE0=00, profile 2935, 46/43/42.
    let x = find(&sim, d, (0x4AE0, 0x00));
    let mut want = vec![(0x400B, 0x40), (0x4AE0, 0x00)];
    want.extend(seek(2935));
    want.extend([(0x400B, 0x46), (0x400B, 0x43), (0x400B, 0x42)]);
    assert_eq!(from(&sim, x - 1, 15), want);
    // Wiper up 1550 (leftover away bit: C2 / C6 C3 C2), 40C0=3A.
    let u = find(&sim, x, (0x40C0, 0x3A));
    let mut want = vec![(0x400B, 0xC2)];
    want.extend(seek(1550));
    want.extend([
        (0x40C0, 0x3A),
        (0x400B, 0xC6),
        (0x400B, 0xC3),
        (0x400B, 0xC2),
    ]);
    assert_eq!(from(&sim, u - 11, 15), want);
    // The sweep never rewrites 0x40C0 (it runs with 3A, as the vendor).
    let sweep = find(&sim, u, (0x4AE0, 0x00));
    assert_eq!(
        from(&sim, sweep - 1, 2),
        vec![(0x400B, 0x42), (0x4AE0, 0x00)]
    );
    assert_eq!(from(&sim, sweep + 1, 10), seek(3470));
    assert_eq!(
        from(&sim, sweep + 11, 3),
        vec![(0x400B, 0x46), (0x400B, 0x43), (0x400B, 0x42)]
    );
    // Head MIC block at 2000.
    let m = find(&sim, sweep, (0x412C, 0xCE));
    assert_eq!(from(&sim, m, 4), le4(0x412C, 0x0019_FFCE));
    assert_eq!(from(&sim, m + 4, 18), HEAD_CONSTANTS.to_vec());
    assert_eq!(from(&sim, m + 22, 2), vec![(0x4160, 0xFF), (0x4161, 0xFF)]);
    assert_eq!(from(&sim, m + 24, 4), le4(0x4128, 0x7F28));
    assert_eq!(from(&sim, m + 28, 4), le4(0x4130, 0));
    assert_eq!(from(&sim, m + 32, 4), le4(0x4134, 1));
    assert_eq!(
        from(&sim, m + 36, 3),
        vec![(0x410B, 0x1E), (0x410B, 0x1E), (0x410B, 0xDE)]
    );
    // Exit 1 (pump still on), pump off, exit 2.
    let mut want = le4(0x4134, 1);
    want.extend([
        (0x410B, 0x5E),
        (0x410B, 0x5E),
        (0x4108, 0x0C),
        (0x410B, 0x1E),
    ]);
    want.extend([(0x401E, 0x00), (0x401F, 0x00)]);
    want.extend(le4(0x4134, 1));
    want.extend([
        (0x410B, 0x1E),
        (0x410B, 0x5E),
        (0x4108, 0x0C),
        (0x410B, 0x1E),
    ]);
    assert_eq!(from(&sim, m + 39, want.len()), want);
    // DE is held for the 8 s pump run.
    let de = sim.writes[m + 38].t;
    let left = sim.writes[m + 39 + 4].t;
    assert!(
        (8_000..8_100).contains(&(left - de)),
        "DE held {} ms",
        left - de
    );
    // Final cap: up 3350 from the sensor.
    let cap = sim
        .writes
        .iter()
        .rposition(|r| (r.addr, r.val) == (0x40C0, 0x3A))
        .unwrap();
    assert_eq!(from(&sim, cap - 4, 4), le4(0x4054, 3350));
}

#[test]
fn clean_never_writes_fire_enables_or_flash_and_de_only_at_2000() {
    let mut sim = Sim::capped();
    run_clean(&mut sim).0.unwrap();
    let de: Vec<&Rec> = sim
        .writes
        .iter()
        .filter(|r| r.addr == 0x410B && r.val == 0xDE)
        .collect();
    assert_eq!(de.len(), 1);
    assert_safe(&sim); // the simulator checks tray = 2000 and pump on at DE
}

/// Overshoot for a home-ward move that should settle at `c`.
fn settle_at(c: f64) -> f64 {
    // The sweep ends at a fractional position; `return_home` targets the
    // rounded count, so the return lands within ±0.5 of `c`.
    c
}

#[test]
fn correction_after_the_return_follows_the_vendor() {
    // Vendor: settled −11 → AWAY 20 (slow park profile); −10 → 18.
    for (c, want) in [(-11.0, "x away 20 tab 50"), (-10.0, "x away 18 tab 50")] {
        let mut sim = Sim::capped();
        sim.home_overshoot = settle_at(c);
        let (r, lines) = run_clean(&mut sim);
        r.unwrap_or_else(|e| panic!("{e}\n{}", lines.join("\n")));
        let back: Vec<&String> = lines
            .iter()
            .filter(|l| l.starts_with("carriage at"))
            .collect();
        let got: i32 = back[2]
            .strip_prefix("carriage at ")
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(got, c as i32, "{back:?}");
        assert!(
            motions(&sim).contains(&want.to_string()),
            "{c}: {:?}",
            motions(&sim)
        );
        assert_safe(&sim);
        assert!(sim.capped_now());
    }
    // −9: no correction.
    let mut sim = Sim::capped();
    sim.home_overshoot = settle_at(-9.0);
    run_clean(&mut sim).0.unwrap();
    assert!(!motions(&sim).iter().any(|e| e.ends_with("tab 50")));
    // Positive side: correction home-ward.
    let mut sim = Sim::capped();
    sim.home_overshoot = settle_at(12.0);
    run_clean(&mut sim).0.unwrap();
    assert!(
        motions(&sim).contains(&"x home 22 tab 50".to_string()),
        "{:?}",
        motions(&sim)
    );
    assert_safe(&sim);
}

#[test]
fn pump_is_off_after_an_error_at_every_point_of_the_clean() {
    let mut reference = Sim::capped();
    run_clean(&mut reference).0.unwrap();
    let n = reference.ops();
    let step = (n / 700).max(1);
    let mut phases = std::collections::BTreeSet::new();
    let mut errors = 0;
    for i in (0..n).step_by(step) {
        let mut sim = Sim::capped();
        sim.fail_op = Some(i);
        let (r, lines) = run_clean(&mut sim);
        if r.is_err() {
            errors += 1;
            let phase = lines
                .iter()
                .rev()
                .find_map(|l| progress_percent(l))
                .map(|p| (p * 10.0) as u32);
            phases.insert(phase);
        }
        assert_safe(&sim);
        // One-shot error: the abort always gets the head back to its cap
        // (or nothing was done at all) and the idle motor back on.
        assert!(sim.capped_now(), "op {i}: not capped\n{}", lines.join("\n"));
        assert_eq!(sim.reg(0x4A0F), 0x20, "op {i}: idle motor not restored");
        assert!(sim.reg(0x410B) != 0xDE, "op {i}: head block left on");
    }
    assert!(errors > 100, "{errors}");
    for p in [
        None,
        Some(0),
        Some(125),
        Some(250),
        Some(375),
        Some(625),
        Some(750),
        Some(875),
        Some(1000),
    ] {
        assert!(
            phases.contains(&p),
            "no fault injected in phase {p:?}: {phases:?}"
        );
    }
}

#[test]
fn pump_is_off_after_an_error_inside_every_pump_run() {
    let mut reference = Sim::capped();
    run_clean(&mut reference).0.unwrap();
    let n = reference.ops();
    let mut hit = 0;
    for i in 0..n {
        let mut sim = Sim::capped();
        sim.fail_op = Some(i);
        let _ = run_clean(&mut sim);
        let Some(k) = sim.events.iter().position(|e| e.starts_with("FAULT")) else {
            continue;
        };
        let ons = sim.events[..k].iter().filter(|e| *e == "pump on").count();
        let offs = sim.events[..k]
            .iter()
            .filter(|e| e.starts_with("pump off"))
            .count();
        if ons > offs {
            hit += 1;
            assert_safe(&sim);
            assert!(sim.capped_now(), "op {i}");
        }
    }
    assert!(hit >= 4, "faults inside pump runs: {hit}");
}

#[test]
fn a_dead_usb_link_ends_without_panicking() {
    let mut reference = Sim::capped();
    run_clean(&mut reference).0.unwrap();
    for d in [10, 200, reference.ops() / 2] {
        let mut sim = Sim::capped();
        sim.dead_from = Some(d);
        let (r, lines) = run_clean(&mut sim);
        assert!(r.is_err());
        assert!(sim.violations.is_empty(), "{:?}", sim.violations);
        assert!(lines.iter().any(|l| l.contains("ERROR")));
    }
}

#[test]
fn a_stuck_tray_stops_before_the_carriage_moves() {
    let mut sim = Sim::capped();
    sim.tray_stuck = true;
    let (r, lines) = run_clean(&mut sim);
    assert!(r.is_err());
    assert!(
        !motions(&sim).iter().any(|e| e.starts_with("x ")),
        "{:?}",
        motions(&sim)
    );
    assert!(!sim.pump_on());
    assert!(sim.violations.is_empty(), "{:?}", sim.violations);
    assert!(lines.iter().any(|l| l.contains("ABORT STOPPED")));
}

#[test]
fn pump_limits_per_run_and_per_operation() {
    let mut sim = Sim::capped();
    let mut log = |_: &str| {};
    let mut m = Maint::new(&mut sim, &mut log);
    assert!(matches!(
        m.pump(8_101, "too long"),
        Err(MaintError::Refused(_))
    ));
    m.pump(8_000, "a").unwrap();
    m.pump(8_000, "b").unwrap();
    assert!(matches!(
        m.pump(4_001, "over 20 s"),
        Err(MaintError::Refused(_))
    ));
    assert!(m.pump_used_ms() <= PUMP_MAX_TOTAL_MS);
    drop(m);
    assert_eq!(sim.pump_runs.len(), 2);
    assert!(sim.pump_total() <= PUMP_MAX_TOTAL_MS);
    assert!(!sim.pump_on());
}

#[test]
fn pump_waits_for_a_moving_motor() {
    let mut sim = Sim::capped();
    let mut log = |_: &str| {};
    let mut m = Maint::new(&mut sim, &mut log);
    m.tray_trigger(3_600, 0x38).unwrap(); // tray starts down
    m.pump(300, "while the tray moves?").unwrap();
    drop(m);
    assert!(sim.violations.is_empty(), "{:?}", sim.violations);
    let down = sim
        .events
        .iter()
        .position(|e| e == "tray down 3600")
        .unwrap();
    let on = sim.events.iter().position(|e| e == "pump on").unwrap();
    assert!(on > down);
    assert!(!sim.moving());
}

#[test]
fn pump_guard_switches_off_on_error_and_on_panic() {
    // Error inside the timed body; Maint's own Drop is skipped.
    let mut sim = Sim::capped();
    let mut log = |_: &str| {};
    let mut m = Maint::new(&mut sim, &mut log);
    let r = m.pump_with(300, "fails", |_| Err(MaintError::Check("boom".into())));
    assert!(r.is_err());
    std::mem::forget(m);
    assert!(!sim.pump_on());
    // Panic inside the body with the idle motor stopped: unwinding switches
    // the pump off and restores the idle motor.
    let mut sim = Sim::capped();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut log = |_: &str| {};
        let mut m = Maint::new(&mut sim, &mut log);
        m.idle_motor_stop().unwrap();
        let _ = m.pump_with(300, "panics", |_| panic!("boom"));
    }));
    assert!(r.is_err());
    assert!(!sim.pump_on());
    assert_eq!(sim.reg(0x4A0F), 0x20);
    // The on write itself fails: the guard still writes the off.
    let mut sim = Sim::capped();
    let k = sim.ops();
    // wait_idle read, 401E read, 401F read, then the on write.
    sim.fail_op = Some(k + 3);
    let mut log = |_: &str| {};
    let mut m = Maint::new(&mut sim, &mut log);
    assert!(m.pump(300, "x").is_err());
    std::mem::forget(m);
    assert_eq!(
        sim.writes
            .iter()
            .map(|r| (r.addr, r.val))
            .collect::<Vec<_>>(),
        vec![(0x401E, 0x00), (0x401F, 0x00)]
    );
    assert!(!sim.pump_on());
}

#[test]
fn guarded_write_refuses_flash_fire_pump_and_de() {
    let mut sim = Sim::capped();
    let a = Allow::default();
    for w in [
        (0x40D0, 0x1D),
        (0x40D6, 0),
        (0x40DF, 0),
        (0x5000, 1),
        (0x5FFF, 1),
        (0x400A, 0x72),
        (0x40E0, 0x30),
        (0x401E, 0x02),
        (0x401F, 0),
        (0x410B, 0xDE),
    ] {
        assert!(
            matches!(
                guarded_write(&mut sim, &[w], a),
                Err(MaintError::Refused(_))
            ),
            "{w:x?}"
        );
    }
    let all = Allow {
        pump: true,
        de: true,
    };
    assert!(guarded_write(&mut sim, &[(0x40D0, 1)], all).is_err());
    assert!(guarded_write(&mut sim, &[(0x40E0, 0x10)], all).is_err());
    // A batch with one bad write sends nothing.
    assert!(guarded_write(&mut sim, &[(0x4A0F, 0), (0x5000, 0)], all).is_err());
    assert!(sim.writes.is_empty());
}

#[test]
fn tray_never_goes_above_3350_or_up_from_off_the_sensor() {
    let mut sim = Sim::capped();
    let mut log = |_: &str| {};
    let mut m = Maint::new(&mut sim, &mut log);
    for h in [3_351, 4_000, 1_000] {
        assert!(matches!(m.tray_up(h), Err(MaintError::Refused(_))), "{h}");
    }
    // Capped (off the sensor): any up is refused.
    assert!(matches!(m.tray_up(2_000), Err(MaintError::Refused(_))));
    m.tray_down().unwrap();
    m.tray_up(3_350).unwrap();
    assert!(matches!(m.tray_up(3_350), Err(MaintError::Refused(_))));
    drop(m);
    assert!(sim.max_tray <= 3_350.0);
    assert!(sim.violations.is_empty());
}

#[test]
fn tray_up_needs_the_carriage_at_home_or_at_the_wipe_start() {
    let mut sim = Sim::capped();
    sim.tray = 0.0;
    sim.x = 100.0;
    let mut log = |_: &str| {};
    let mut m = Maint::new(&mut sim, &mut log);
    assert!(matches!(m.tray_up(2_000), Err(MaintError::Refused(_))));
    assert!(matches!(m.tray_up(1_550), Err(MaintError::Refused(_))));
    drop(m);
    sim.x = 1_565.0;
    let mut m = Maint::new(&mut sim, &mut log);
    assert!(matches!(m.tray_up(2_000), Err(MaintError::Refused(_))));
    m.tray_up(1_550).unwrap();
    drop(m);
    assert!(sim.violations.is_empty());
}

#[test]
fn carriage_refuses_to_move_with_the_tray_raised() {
    let mut sim = Sim::capped();
    let mut log = |_: &str| {};
    let mut m = Maint::new(&mut sim, &mut log);
    m.h = Some(TRAY_CAP);
    for wipe in [false, true] {
        assert!(matches!(
            m.x_move(2_935, Direction::Away, PROFILE_SEEK, wipe, 4_000),
            Err(MaintError::Refused(_))
        ));
    }
    // Out of range even with the tray down.
    m.tray_down().unwrap();
    assert!(matches!(
        m.x_move(9_000, Direction::Away, PROFILE_SEEK, false, 4_000),
        Err(MaintError::Refused(_))
    ));
    assert!(matches!(
        m.x_move(200, Direction::Toward, PROFILE_SEEK, false, 4_000),
        Err(MaintError::Refused(_))
    ));
    drop(m);
    assert!(!sim.events.iter().any(|e| e.starts_with("x ")));
}

#[test]
fn nothing_moves_when_the_prechecks_fail() {
    let setups: [fn(&mut Sim); 3] = [
        |s| s.set_status(0x37),
        // Not a key code: a fault value is never acknowledged.
        |s| s.set(0x400D, 0x50),
        |s| s.x = 400.0,
    ];
    for setup in setups {
        for op in 0..3 {
            let mut sim = Sim::capped();
            setup(&mut sim);
            let mut log = |_: &str| {};
            let r = match op {
                0 => clean(&mut sim, &mut log),
                1 => load_ink(&mut sim, &mut log),
                _ => tray_test(&mut sim, 1_900, &mut log),
            };
            assert!(matches!(r, Err(MaintError::Refused(_))));
            assert!(
                !sim.events
                    .iter()
                    .any(|e| e.starts_with("tray") || e.starts_with("x ") || e == "pump on"),
                "{:?}",
                sim.events
            );
        }
    }
}

#[test]
fn load_ink_is_one_capped_pump_run_with_the_idle_motor_stopped() {
    let mut sim = Sim::capped();
    let mut lines = Vec::new();
    load_ink(&mut sim, &mut |l: &str| lines.push(l.to_string())).unwrap();
    assert_safe(&sim);
    assert_eq!(
        motions(&sim),
        vec!["idle motor 00", "pump on", "pump off", "idle motor 20"]
    );
    let run = sim.pump_runs[0];
    assert!((5_000..=5_300).contains(&run), "{run}");
    // The off is written again 125 ms later, as the vendor does.
    let offs: Vec<u64> = sim
        .writes
        .iter()
        .filter(|r| (r.addr, r.val) == (0x401E, 0))
        .map(|r| r.t)
        .collect();
    assert!(offs.windows(2).any(|w| w[1] - w[0] >= 125), "{offs:?}");
    assert!(sim.capped_now());
    assert!(sim.panel.iter().any(|p| p.starts_with("Load Ink")));
}

#[test]
fn load_ink_caps_first_when_uncapped() {
    let mut sim = Sim::capped();
    sim.tray = 0.0;
    load_ink(&mut sim, &mut |_: &str| {}).unwrap();
    assert_eq!(motions(&sim)[0], "tray up 3350");
    assert_safe(&sim);
}

#[test]
fn load_ink_error_at_every_point_switches_the_pump_off() {
    let mut reference = Sim::capped();
    load_ink(&mut reference, &mut |_: &str| {}).unwrap();
    for i in 0..reference.ops() {
        let mut sim = Sim::capped();
        sim.fail_op = Some(i);
        let _ = load_ink(&mut sim, &mut |_: &str| {});
        assert_safe(&sim);
        assert!(sim.capped_now(), "op {i}");
        assert_eq!(sim.reg(0x4A0F), 0x20, "op {i}");
    }
}

#[test]
fn tray_test_raises_without_pump_and_ends_capped() {
    for h in [1_900, 2_000] {
        let mut sim = Sim::capped();
        tray_test(&mut sim, h, &mut |_: &str| {}).unwrap();
        assert_safe(&sim);
        assert_eq!(
            motions(&sim),
            vec![
                "tray down 3600".to_string(),
                format!("tray up {h}"),
                "tray down 3600".into(),
                "tray up 3350".into()
            ]
        );
        assert!(sim.pump_runs.is_empty());
        assert!(!sim.writes.iter().any(|r| r.addr == 0x401E && r.val != 0));
        assert!(sim.capped_now());
        // Held ≥ 5 s at the test height.
        let ups: Vec<u64> = sim
            .writes
            .iter()
            .filter(|r| r.addr == 0x40C0)
            .map(|r| r.t)
            .collect();
        assert!(ups[2] - ups[1] >= 5_000, "{ups:?}");
    }
    let mut sim = Sim::capped();
    assert!(tray_test(&mut sim, 2_500, &mut |_: &str| {}).is_err());
    assert!(sim.events.iter().all(|e| !e.starts_with("tray")));
}

#[test]
fn tray_test_error_at_every_point_ends_capped() {
    let mut reference = Sim::capped();
    tray_test(&mut reference, 2_000, &mut |_: &str| {}).unwrap();
    for i in 0..reference.ops() {
        let mut sim = Sim::capped();
        sim.fail_op = Some(i);
        let _ = tray_test(&mut sim, 2_000, &mut |_: &str| {});
        assert_safe(&sim);
        assert!(sim.capped_now(), "op {i}");
    }
}

#[test]
fn clean_from_an_uncapped_head_skips_the_capped_pulse() {
    let mut sim = Sim::capped();
    sim.tray = 0.0;
    run_clean(&mut sim).0.unwrap();
    assert_safe(&sim);
    assert_eq!(sim.pump_runs.len(), 3);
    assert_eq!(motions(&sim)[1], "x away 2935 tab 400");
}

#[test]
fn progress_lines_parse() {
    assert_eq!(progress_percent("[37.5%] uncap, wipe, return"), Some(37.5));
    assert_eq!(progress_percent("  [100.0%] cap"), Some(100.0));
    assert_eq!(progress_percent("tray up 1550"), None);
}

#[test]
fn a_pending_panel_key_is_acknowledged_and_no_longer_blocks_maintenance() {
    // The 2026-12-18 state: DOWN (0x75) latched, never acknowledged.
    for op in 0..3 {
        let mut sim = Sim::capped();
        sim.set(0x400D, 0x75);
        let mut lines = Vec::new();
        let mut log = |l: &str| lines.push(l.to_string());
        match op {
            0 => clean(&mut sim, &mut log),
            1 => load_ink(&mut sim, &mut log),
            _ => tray_test(&mut sim, 1_900, &mut log),
        }
        .unwrap();
        assert_eq!(sim.key_acks, 1);
        assert_safe(&sim);
        let acks: Vec<u8> = sim
            .writes
            .iter()
            .filter(|w| w.addr == 0x4008)
            .map(|w| w.val)
            .collect();
        assert_eq!(acks, vec![0x15, 0x11]);
    }
}

#[test]
fn a_key_held_through_the_precheck_refuses_with_nothing_moved() {
    let mut sim = Sim::capped();
    sim.hold_key(0x79);
    let r = clean(&mut sim, &mut |_: &str| {});
    assert!(
        matches!(&r, Err(MaintError::Refused(e)) if e.contains("held down")),
        "{r:?}"
    );
    assert!(
        !sim.events
            .iter()
            .any(|e| e.starts_with("tray") || e.starts_with("x ") || e == "pump on")
    );
}

// ── power flush (CAPTURE013) ────────────────────────────────────────────

fn run_flush(sim: &mut Sim) -> (R<()>, Vec<String>) {
    let mut lines = Vec::new();
    let r = power_flush(sim, &mut |l: &str| lines.push(l.to_string()));
    (r, lines)
}

/// The flush's own budget instead of the clean's 20 s.
fn assert_safe_flush(sim: &Sim) {
    assert!(
        sim.violations.is_empty(),
        "violations: {:#?}",
        sim.violations
    );
    assert!(!sim.pump_on(), "pump left on");
    assert!(
        sim.max_tray <= TRAY_MAX as f64,
        "tray reached {}",
        sim.max_tray
    );
    assert!(
        sim.writes.iter().all(|w| !is_flash(w.addr)),
        "flash written"
    );
    assert!(
        sim.writes
            .iter()
            .all(|w| w.addr != 0x400A && w.addr != 0x40E0),
        "fire enable written"
    );
    for r in &sim.pump_runs {
        assert!(*r <= PUMP_MAX_RUN_MS + PUMP_OVERRUN_MS, "pump run {r} ms");
    }
    assert!(
        sim.pump_total() <= POWER_FLUSH_PUMP_MAX_MS,
        "pump total {}",
        sim.pump_total()
    );
}

#[test]
fn power_flush_is_a_capped_pump_and_soak_then_the_head_clean() {
    let mut sim = Sim::capped();
    let (r, lines) = run_flush(&mut sim);
    r.unwrap_or_else(|e| panic!("{e}\n{}", lines.join("\n")));
    assert_safe_flush(&sim);
    assert!(sim.capped_now(), "not capped at the end");
    // Pump runs 5000 / 300 / 4000 / 8000 / 6000 ms (CAPTURE013).
    let runs = &sim.pump_runs;
    assert_eq!(runs.len(), 5, "{runs:?}");
    for (got, want) in runs.iter().zip([5_000u64, 300, 4_000, 8_000, 6_000]) {
        assert!((want..=want + 100).contains(got), "{runs:?}");
    }
    // The first run is capped, with the idle motor stopped, before any move;
    // then the clean's sequence, unchanged.
    let m = motions(&sim);
    assert_eq!(&m[..3], ["idle motor 00", "pump on", "pump off"]);
    let mut clean_sim = Sim::capped();
    run_clean(&mut clean_sim).0.unwrap();
    let c = motions(&clean_sim);
    assert_eq!(m[3..], c[1..], "the rest is the head clean");
    // 8.3 s of soak between the 5 s run and the 0.3 s pulse.
    let soak = lines.iter().any(|l| l.contains("soak 8.3 s"));
    assert!(soak, "{}", lines.join("\n"));
}

#[test]
fn power_flush_is_refused_unless_capped_at_home() {
    for setup in [|s: &mut Sim| s.tray = 0.0, |s: &mut Sim| s.x = 400.0] {
        let mut sim = Sim::capped();
        setup(&mut sim);
        let (r, lines) = run_flush(&mut sim);
        assert!(
            matches!(r, Err(MaintError::Refused(_))),
            "{r:?}\n{}",
            lines.join("\n")
        );
        assert!(
            !sim.events
                .iter()
                .any(|e| e == "pump on" || e.starts_with("x ")),
            "{:?}",
            sim.events
        );
    }
}

#[test]
fn the_clean_keeps_its_20_s_pump_budget() {
    // Only the flush may pump more than 20 s: a clean that needed the
    // flush's extra 5 s would be refused.
    let mut sim = Sim::capped();
    let mut log = |_: &str| {};
    let mut m = Maint::new(&mut sim, &mut log);
    m.pump(5_000, "test").unwrap();
    m.pump(8_000, "test").unwrap();
    assert!(matches!(m.pump(8_000, "test"), Err(MaintError::Refused(_))));
}

#[test]
fn pump_is_off_after_an_error_at_every_point_of_the_power_flush() {
    let mut reference = Sim::capped();
    run_flush(&mut reference).0.unwrap();
    let n = reference.ops();
    let step = (n / 400).max(1);
    let mut errors = 0;
    for i in (0..n).step_by(step) {
        let mut sim = Sim::capped();
        sim.fail_op = Some(i);
        let (r, lines) = run_flush(&mut sim);
        errors += r.is_err() as usize;
        assert_safe_flush(&sim);
        assert!(sim.capped_now(), "op {i}: not capped\n{}", lines.join("\n"));
        assert_eq!(sim.reg(0x4A0F), 0x20, "op {i}: idle motor not restored");
        assert!(sim.reg(0x410B) != 0xDE, "op {i}: head block left on");
    }
    assert!(errors > 50, "{errors}");
}

/// FNV-1a over every write (address, value), in order: a stable fingerprint
/// of what an operation sends.
pub(crate) fn writes_digest(writes: &[Rec]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for w in writes {
        for b in [(w.addr >> 8) as u8, w.addr as u8, w.val] {
            h ^= b as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    h
}

#[test]
fn the_pro_clean_and_flush_send_exactly_what_1_8_3_sent() {
    let mut sim = Sim::capped();
    let (r, _) = run_clean(&mut sim);
    assert!(r.is_ok());
    let clean = writes_digest(&sim.writes);
    let mut sim = Sim::capped();
    assert!(power_flush(&mut sim, &mut |_| {}).is_ok());
    let flush = writes_digest(&sim.writes);
    // Digests of 1.8.3 (main b2bf3f8), same scenarios.
    assert_eq!(
        (clean, flush),
        (PRO_CLEAN_183, PRO_FLUSH_183),
        "the Pro's maintenance writes changed: {clean:#x} {flush:#x}"
    );
}
const PRO_CLEAN_183: u64 = 0x311c_aa75_0c1a_4f42;
const PRO_FLUSH_183: u64 = 0xb4dd_ec0a_8dbb_b7d4;

#[test]
fn the_original_cleans_with_its_own_pump_bit_and_wellprints_timings() {
    let mut sim = Sim::capped();
    sim.model = opendtf_protocol::model::PrinterModel::Original;
    let (r, lines) = run_clean(&mut sim);
    assert!(r.is_ok(), "{r:?}\n{}", lines.join("\n"));
    assert_safe(&sim);
    // Pump on only ever with bit 3; never the Pro's bit 1 or the cutter.
    for w in sim.writes.iter().filter(|w| w.addr == 0x401E) {
        assert!(w.val == 0x00 || w.val == 0x08, "401E={:#04x}", w.val);
    }
    let runs: Vec<u64> = sim.pump_runs.clone();
    assert_eq!(runs.len(), 3, "{runs:?}");
    for (got, want) in runs.iter().zip([300, 4_100, 8_000]) {
        assert!(*got >= want && *got <= want + PUMP_OVERRUN_MS, "{runs:?}");
    }
    assert!(sim.capped_now(), "ends capped");
    assert!(sim.writes.iter().all(|w| !is_flash(w.addr)));
    // Wellprint's station moves (ben-r5): the 4270-step sweep ending near
    // 3819, the slower return home, and the tray straight from 2000 to the
    // cap with no drain after the head block.
    let len = |i: usize| {
        u32::from_le_bytes([0, 1, 2, 3].map(|k| {
            sim.writes[..i]
                .iter()
                .rev()
                .find(|w| w.addr == 0x4054 + k)
                .map_or(0, |w| w.val)
        }))
    };
    let div = |i: usize| {
        u32::from_le_bytes([0, 1, 2, 3].map(|k| {
            sim.writes[..i]
                .iter()
                .rev()
                .find(|w| w.addr == 0x405C + k)
                .map_or(0, |w| w.val)
        }))
    };
    let starts: Vec<usize> = (0..sim.writes.len())
        .filter(|&i| {
            sim.writes[i].addr == 0x400B && matches!(sim.writes[i].val, 0x41 | 0x43 | 0xC1 | 0xC3)
        })
        .collect();
    let moves: Vec<(u32, u32)> = starts.iter().map(|&i| (len(i), div(i))).collect();
    assert!(moves.contains(&(4_270, 85_667_973)), "{moves:?}");
    assert!(moves.iter().any(|m| m.1 == 161_333_284), "{moves:?}");
    assert!(moves.contains(&(1_350, 85_667_973)), "{moves:?}");
    assert!((3_800.0..=3_840.0).contains(&sim.x_max), "{}", sim.x_max);
}

/// The station range widens only to cover a profile's sweep, never past
/// its hard ceiling; the Pro's stays as it was.
#[test]
fn the_station_range_follows_the_sweep_within_its_ceiling() {
    use opendtf_protocol::model::PrinterModel;
    assert_eq!(crate::maint::x_range(PrinterModel::Pro), X_RANGE);
    assert_eq!(
        crate::maint::sweep_end_range(PrinterModel::Pro),
        (3_380, 3_430)
    );
    let o = crate::maint::x_range(PrinterModel::Original);
    assert!(o.1 > 3_830 && o.1 <= crate::maint::X_RANGE_MAX, "{o:?}");
}

#[test]
fn the_original_flushes_with_one_capped_run_and_no_clean() {
    let mut sim = Sim::capped();
    sim.model = opendtf_protocol::model::PrinterModel::Original;
    let mut lines = Vec::new();
    let r = power_flush(&mut sim, &mut |l: &str| lines.push(l.to_string()));
    assert!(r.is_ok(), "{r:?}\n{}", lines.join("\n"));
    assert_safe(&sim);
    assert_eq!(sim.pump_runs.len(), 1, "{:?}", sim.pump_runs);
    let ran = sim.pump_runs[0];
    assert!((7_600..=7_600 + PUMP_OVERRUN_MS).contains(&ran));
    assert!(
        sim.writes
            .iter()
            .all(|w| w.addr != 0x401E || w.val & 0x02 == 0)
    );
    assert!(sim.capped_now());
}

#[test]
fn a_pro_pump_write_on_an_original_is_a_violation() {
    // The simulator itself catches the wrong bit (guards the guard).
    let mut sim = Sim::capped();
    sim.model = opendtf_protocol::model::PrinterModel::Original;
    let _ = sim.wr(&[(0x401E, 0x02)]);
    assert!(!sim.violations.is_empty());
}

/// The original M1630's clean, flush and ink load, and the Pro's ink load,
/// pinned. The Pro's is what 1.8.5 sent (main cb80d4d). The original's
/// changed in 1.11.2 with its profile's Wellprint values: the white
/// circulation kept off at the end (was 0x0ea3_432f_ac52_2752 and
/// 0x961b_2f7c_296c_d568 twice), Load Ink 7.6 s, and the clean's Wellprint
/// station moves (the longer sweep, the slower return, straight to the cap).
#[test]
fn maintenance_sends_exactly_what_1_8_5_sent() {
    use opendtf_protocol::model::PrinterModel;
    let digest_of = |model: PrinterModel, op: &dyn Fn(&mut Sim) -> bool| {
        let mut sim = Sim::capped();
        sim.model = model;
        assert!(op(&mut sim));
        writes_digest(&sim.writes)
    };
    let clean = |s: &mut Sim| run_clean(s).0.is_ok();
    let flush = |s: &mut Sim| power_flush(s, &mut |_| {}).is_ok();
    let load = |s: &mut Sim| load_ink(s, &mut |_| {}).is_ok();
    assert_eq!(
        (
            digest_of(PrinterModel::Original, &clean),
            digest_of(PrinterModel::Original, &flush),
            digest_of(PrinterModel::Original, &load),
            digest_of(PrinterModel::Pro, &load),
        ),
        (
            0x78aa_f110_0215_a38e,
            0x6ca9_6ba5_656d_475d,
            0x6ca9_6ba5_656d_475d,
            0x56fb_3611_98f0_64be,
        )
    );
}

/// A field report (2027-01-01): a tray that ran its steps but never left its sensor
/// (400F=0x19, 4A0C=0x00). The log says where the carriage was, the tray
/// sensor and motor state before and after, and the last step that worked.
#[test]
fn a_failing_tray_up_logs_the_carriage_and_the_sensor_before_and_after() {
    let mut sim = Sim::capped();
    let mut lines = Vec::new();
    {
        let mut log = |l: &str| lines.push(l.to_string());
        let mut m = Maint::new(&mut sim, &mut log);
        m.title = "Clean...";
        m.tray_down().unwrap();
        m.io.tray_stuck = true;
        assert!(m.tray_up(TRAY_CLEAN).is_err());
    }
    let ok = lines
        .iter()
        .find(|l| l.starts_with("clean: tray down to the sensor"))
        .unwrap_or_else(|| panic!("{lines:#?}"));
    assert!(ok.contains("sensor stop 0x13"), "{ok}");
    let fail = lines
        .iter()
        .find(|l| l.starts_with("FAILED clean: tray up 2000"))
        .unwrap_or_else(|| panic!("{lines:#?}"));
    for want in [
        "carriage 2",
        "before 400F=",
        "4A0C=0x00",
        "after 400F=0x19 4A0C=0x00",
        "natural end 0x19",
        " ms",
        "last good step: clean: tray down to the sensor",
    ] {
        assert!(fail.contains(want), "{want:?} in {fail}");
    }
}

/// Tray moves the simulator saw.
fn tray_moves(sim: &Sim) -> usize {
    sim.events.iter().filter(|e| e.starts_with("tray")).count()
}

/// A station whose tray runs its steps but doesn't move: one failed move,
/// then every later clean, tray test and cap is refused without moving
/// anything, until the user tries it again.
#[test]
fn a_tray_that_doesnt_move_is_stopped_after_one_move_and_stays_stopped() {
    crate::station::clear_fault();
    let mut sim = Sim::capped();
    sim.tray_stuck = true;
    let (r, _) = run_clean(&mut sim);
    let e = r.unwrap_err().to_string();
    assert!(e.contains("cleaning station didn't move"), "{e}");
    assert!(crate::station::fault().is_some());
    let n = tray_moves(&sim);
    assert_eq!(n, 1, "one try: {:?}", motions(&sim));
    // The printer power-cycled (a new session of the board, same app):
    // still refused, nothing moves.
    let mut sim = Sim::capped();
    sim.tray_stuck = true;
    let (r, _) = run_clean(&mut sim);
    assert!(r.unwrap_err().to_string().contains("cleaning station"));
    assert_eq!(tray_moves(&sim), 0, "{:?}", motions(&sim));
    assert!(tray_test(&mut sim, TRAY_JOB, &mut |_| {}).is_err());
    assert_eq!(tray_moves(&sim), 0);
    assert!(!sim.pump_on());
    // Tried again on purpose, fixed: the clean runs.
    crate::station::clear_fault();
    let mut sim = Sim::capped();
    let (r, lines) = run_clean(&mut sim);
    r.unwrap_or_else(|e| panic!("{e}\n{}", lines.join("\n")));
    assert!(sim.capped_now());
}

/// A field report's case: the bottom sensor reads "at the bottom" while the tray is
/// capped. The clean takes it at its word once (there's nothing else to
/// read), its first rise fails, and nothing moves the station again.
#[test]
fn a_sensor_stuck_at_the_bottom_is_refused_after_one_failed_rise() {
    crate::station::clear_fault();
    let mut sim = Sim::capped();
    sim.sensor_home = true;
    let (r, _) = run_clean(&mut sim);
    assert!(r.is_err());
    assert!(crate::station::fault().is_some());
    let ups = sim
        .events
        .iter()
        .filter(|e| e.starts_with("tray up"))
        .count();
    assert_eq!(ups, 1, "one rise only: {:?}", motions(&sim));
    let before = tray_moves(&sim);
    let (r, _) = run_clean(&mut sim);
    assert!(r.is_err());
    assert_eq!(tray_moves(&sim), before, "nothing more");
    crate::station::clear_fault();
}

/// A bottom sensor that trips at once while the tray comes down from the
/// cap: the down is implausibly quick, so no rise follows.
#[test]
fn a_sensor_that_trips_too_early_is_refused_before_any_rise() {
    crate::station::clear_fault();
    let mut sim = Sim::capped();
    let mut lines = Vec::new();
    {
        let mut log = |l: &str| lines.push(l.to_string());
        let mut m = Maint::new(&mut sim, &mut log);
        m.title = "Clean...";
        m.h = Some(TRAY_CAP);
        m.io.sensor_home = true;
        let e = m.tray_down().unwrap_err().to_string();
        assert!(e.contains("cleaning station didn't move"), "{e}");
        assert!(m.tray_up(TRAY_CLEAN).is_err());
    }
    assert!(crate::station::fault().is_some());
    assert!(
        !sim.events.iter().any(|e| e.starts_with("tray up")),
        "{:?}",
        sim.events
    );
    crate::station::clear_fault();
}
