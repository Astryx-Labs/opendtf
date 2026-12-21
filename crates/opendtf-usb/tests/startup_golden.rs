//! Golden test: the built-in start-up puts exactly the same transfers on the
//! wire, in the same order, as before the runner's overhead work (progress
//! throttling, per-phase timing, the USB read path). Never touches USB: the
//! board is a simulator behind the runner's `Link`.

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
const SCRIPT_HASH: u64 = 0xcba0_9d1f_6f48_4f92;
/// The runner's sends and reply reads on the simulated board, pinned.
const WIRE_HASH: u64 = 0x98c1_2c29_8908_63b5;

#[test]
fn builtin_startup_is_byte_identical_on_the_wire() {
    let script = builtin();
    let mut h = Fnv::new();
    h.eat(&script.to_bytes());
    let mut rec = Rec::new();
    let r = run_on(&mut rec, &script, RunOptions::builtin(), &mut |_| {}).unwrap();
    eprintln!(
        "script {:#018x} wire {:#018x} sends {} replies {}",
        h.0, rec.wire.0, rec.sends, rec.replies
    );
    assert_eq!(h.0, SCRIPT_HASH, "generated script changed");
    assert_eq!(rec.wire.0, WIRE_HASH, "transfers on the wire changed");
    assert_eq!(rec.sends, 39_134, "39 132 transfers + 2 waits");
    assert_eq!(r.sent, 39_134);
    assert_eq!(rec.controls, 0, "never sends the vendor authentication");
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
    assert_eq!(rec.sleeps, pauses);
    assert_eq!(pauses.iter().sum::<u64>(), 3_860);
}
