//! Golden test: the built-in start-up puts exactly the same transfers on the
//! wire, in the same order, as before the runner's overhead work (progress
//! throttling, per-phase timing, the USB read path). Never touches USB: the
//! board is a simulator behind the runner's `Link`.
//!
//! The CAPTURE015 edits (2026-12-21: first pause, `0x410B` read-modify-write,
//! register block after the upload) changed the pinned values on purpose;
//! `differs_from_the_previous_startup_only_by_the_capture015_edits` proves
//! that undoing exactly those edits gives the previous golden values.

use std::collections::HashMap;

use opendtf_usb::UsbError;
use opendtf_usb::startup::{Link, RunOptions, Step, builtin, run_on};

/// 64-bit FNV-1a, enough to pin a byte sequence.
#[derive(Clone, Copy)]
struct Fnv(u64);
impl Fnv {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
    fn eat(&mut self, b: &[u8]) {
        for &x in b {
            self.0 ^= x as u64;
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }
}

/// Transfers the register block after the upload adds: 6 writes, 6 reads,
/// 6 write-backs (read-modify-writes).
const END_BLOCK_SENDS: usize = 18;

/// Simulated board (register memory, head waveform memory, 0x400F idle) that
/// records every call the runner makes.
struct Rec {
    regs: HashMap<u16, u8>,
    wave: HashMap<u16, u8>,
    queue: std::collections::VecDeque<Vec<u8>>,
    /// Sends, replies taken and sleeps, in order.
    wire: Fnv,
    sends: usize,
    replies: usize,
    controls: usize,
    sleeps: Vec<u64>,
}

impl Rec {
    fn new() -> Self {
        Self {
            regs: HashMap::new(),
            wave: HashMap::new(),
            queue: Default::default(),
            wire: Fnv::new(),
            sends: 0,
            replies: 0,
            controls: 0,
            sleeps: Vec::new(),
        }
    }
}

impl Link for Rec {
    fn send(&mut self, data: &[u8]) -> Result<(), UsbError> {
        self.sends += 1;
        self.wire.eat(b"S");
        self.wire.eat(&(data.len() as u32).to_le_bytes());
        self.wire.eat(data);
        let mut reply = Vec::new();
        for op in data.as_chunks::<4>().0 {
            let a = u16::from_le_bytes([op[1], op[2]]);
            let wa = u16::from_le_bytes([
                *self.regs.get(&0x41c0).unwrap_or(&0),
                *self.regs.get(&0x41c1).unwrap_or(&0),
            ]);
            match op[3] {
                0x80 if a == 0x41c2 => {
                    self.wave.insert(wa, op[0]);
                }
                0x80 => {
                    self.regs.insert(a, op[0]);
                }
                _ => {
                    let v = match a {
                        0x41c2 => *self.wave.get(&wa).unwrap_or(&0),
                        0x400f => 0x13,
                        _ => *self.regs.get(&a).unwrap_or(&0),
                    };
                    reply.extend_from_slice(&[v, op[1], op[2], 0x81]);
                }
            }
        }
        if !reply.is_empty() {
            self.queue.push_back(reply);
        }
        Ok(())
    }
    fn reply(&mut self) -> Result<Vec<u8>, UsbError> {
        self.replies += 1;
        self.wire.eat(b"R");
        self.queue
            .pop_front()
            .ok_or_else(|| UsbError::Io(std::io::ErrorKind::TimedOut.into()))
    }
    fn control(&mut self, setup: [u8; 8], data: &[u8]) -> Result<(), UsbError> {
        self.controls += 1;
        self.wire.eat(b"C");
        self.wire.eat(&setup);
        self.wire.eat(data);
        Ok(())
    }
    fn sleep(&mut self, d: std::time::Duration) {
        self.sleeps.push(d.as_millis() as u64);
    }
}

/// The generated script, serialized, pinned.
const SCRIPT_HASH: u64 = 0xfe39_7264_6ee5_3402;
/// The runner's sends and reply reads on the simulated board, pinned.
const WIRE_HASH: u64 = 0x1a28_2693_137a_275f;

/// The same two values before the CAPTURE015 edits (first pause 424 + 79 ms,
/// fixed `0x410B` pulse 00/4E/0E, no register block after the upload).
const PREVIOUS_SCRIPT_HASH: u64 = 0xcba0_9d1f_6f48_4f92;
const PREVIOUS_WIRE_HASH: u64 = 0x98c1_2c29_8908_63b5;

/// Script and wire hashes, sends, and the run's pauses.
fn pin(script: &opendtf_usb::startup::Script) -> (u64, u64, usize, Vec<u64>) {
    let mut h = Fnv::new();
    h.eat(&script.to_bytes());
    let mut rec = Rec::new();
    let r = run_on(&mut rec, script, RunOptions::builtin(), &mut |_| {}).unwrap();
    assert_eq!(r.sent, rec.sends);
    assert_eq!(rec.controls, 0, "never sends the vendor authentication");
    (h.0, rec.wire.0, rec.sends, rec.sleeps)
}

/// The new start-up is the previous one plus exactly the CAPTURE015 edits:
/// undoing them gives the previous golden script and wire, byte for byte.
#[test]
fn differs_from_the_previous_startup_only_by_the_capture015_edits() {
    use opendtf_protocol::startup_m1630::without_capture015_edits;
    let (script, wire, sends, _) = pin(&without_capture015_edits(&builtin()));
    assert_eq!(script, PREVIOUS_SCRIPT_HASH, "previous script");
    assert_eq!(wire, PREVIOUS_WIRE_HASH, "previous wire");
    assert_eq!(sends, 39_134);
}

#[test]
fn builtin_startup_is_byte_identical_on_the_wire() {
    let script = builtin();
    let (h, wire, sends, sleeps) = pin(&script);
    eprintln!("script {h:#018x} wire {wire:#018x} sends {sends}");
    assert_eq!(h, SCRIPT_HASH, "generated script changed");
    assert_eq!(wire, WIRE_HASH, "transfers on the wire changed");
    // 39 132 transfers + 2 waits, + the register block after the upload.
    assert_eq!(sends, 39_134 + END_BLOCK_SENDS);
    // Every pause of the script, in order and unchanged (the polls end at
    // once on the simulator, so no 5 ms retry pauses).
    let pauses: Vec<u64> = script
        .steps
        .iter()
        .filter_map(|s| match s {
            Step::Sleep { ms } => Some(*ms),
            _ => None,
        })
        .collect();
    assert_eq!(sleeps, pauses);
    // 3 860 ms before, minus 424 + 79 ms, plus 29 ms (CAPTURE015 §4).
    assert_eq!(pauses.iter().sum::<u64>(), 3_860 - 424 - 79 + 29);
}

/// The user's white-ink timing: the vendor's (Lancelot default) is the
/// golden start-up byte for byte; another one changes only the stir and
/// circulation bytes, with the same transfers and pauses.
#[test]
fn white_ink_timing_changes_only_its_own_bytes() {
    use opendtf_usb::maint::WhiteTiming;
    use opendtf_usb::startup::builtin_with;
    let (h, wire, sends, _) = pin(&builtin_with(WhiteTiming::default()));
    assert_eq!((h, wire), (SCRIPT_HASH, WIRE_HASH), "default = golden");
    let t = WhiteTiming {
        loop_every_min: 720,
        loop_for_s: 90,
        stir_every_min: 20,
        stir_for_s: 45,
    };
    let custom = builtin_with(t);
    let (ch, cwire, csends, _) = pin(&custom);
    assert_eq!(csends, sends, "same transfers");
    assert_ne!(ch, SCRIPT_HASH);
    assert_ne!(cwire, WIRE_HASH);
    let a = builtin().to_bytes();
    let b = custom.to_bytes();
    assert_eq!(a.len(), b.len());
    // stir 40C3/40C6 (interval 30 → 20), 40C4/40C5 (run 60 → 45);
    // loop 4078/407B (1438 → 720 = 0x02D0), 4079/407A (60 → 90).
    let diffs: Vec<(u8, u8)> = a
        .iter()
        .zip(&b)
        .filter(|(x, y)| x != y)
        .map(|(x, y)| (*x, *y))
        .collect();
    assert_eq!(
        diffs,
        [
            (0x1e, 20),
            (0x3c, 45),
            (0x9e, 0xd0),
            (0x05, 0x02),
            (0x3c, 90)
        ]
    );
}
