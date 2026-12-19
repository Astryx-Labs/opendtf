//! Turn a captured vendor-driver session into a replayable start-up script.
//!
//! The script is built **at run time from the user's own capture** and never
//! stored in the repository (clean-room rule: vendor-generated data such as the
//! head-board upload and board tables stays out of git).
//!
//! Register traffic on EP 0x02 / 0x82 becomes [`Step::Out`]. Runs of identical
//! read-only transfers (the driver waiting for a status bit) collapse into
//! [`Step::Poll`]: repeat the read until the reply equals the one that ended
//! the driver's wait. Pauses longer than [`MIN_SLEEP_US`] become
//! [`Step::Sleep`]. Vendor control transfers become [`Step::Ctrl`] so the
//! caller can decide whether to send them.

use crate::{CaptureError, Direction, Transfer, TransferType};

/// Register command endpoints of the M1630 Pro board.
pub const EP_CMD_OUT: u8 = 0x02;
pub const EP_CMD_IN: u8 = 0x82;
/// Raster (pass data) endpoint.
pub const EP_RASTER: u8 = 0x01;
/// Gaps shorter than this are not reproduced.
pub const MIN_SLEEP_US: u64 = 30_000;
/// Longest timed wait (a constant-status polling run) reproduced as a sleep.
pub const MAX_TIMED_WAIT_MS: u64 = 15_000;
/// Longest pause reproduced as a sleep.
pub const MAX_SLEEP_US: u64 = 2_000_000;

pub use opendtf_protocol::startup::{Script, Step, poll_satisfied};

fn has_reads(data: &[u8]) -> bool {
    data.as_chunks::<4>().0.iter().any(|op| op[3] == 0x81)
}

fn read_only(data: &[u8]) -> bool {
    !data.is_empty()
        && data.len().is_multiple_of(4)
        && data.as_chunks::<4>().0.iter().all(|op| op[3] == 0x81)
}

/// Read a capture file and extract the start-up script for `device` in the
/// window `[from_s, to_s)` seconds after its first register command.
pub fn script_from_file(
    path: &std::path::Path,
    device: u16,
    from_s: f64,
    to_s: f64,
) -> Result<Script, CaptureError> {
    let buf = std::fs::read(path)?;
    let transfers = crate::decode(&crate::read_capture(&buf)?)?;
    script_from_transfers(&transfers, device, from_s, to_s)
}

/// [`extract`] over a window given in seconds after the first register
/// command of `device`, wrapped as a [`Script`].
pub fn script_from_transfers(
    transfers: &[Transfer],
    device: u16,
    from_s: f64,
    to_s: f64,
) -> Result<Script, CaptureError> {
    let t0 = transfers
        .iter()
        .filter(|t| t.device == device && t.endpoint == EP_CMD_OUT && !t.is_completion)
        .map(|t| t.ts_us)
        .min()
        .ok_or(CaptureError::NoCommands(device))?;
    let steps = extract(
        transfers,
        device,
        t0 + (from_s * 1e6) as u64,
        t0 + (to_s * 1e6) as u64,
    );
    Ok(Script {
        device,
        from_ms: (from_s * 1000.0).round() as u32,
        to_ms: (to_s * 1000.0).round() as u32,
        steps,
    })
}

/// Build the script from the transfers of `device` with timestamps in
/// `[from_us, to_us)`.
pub fn extract(transfers: &[Transfer], device: u16, from_us: u64, to_us: u64) -> Vec<Step> {
    // 1. Raw, ordered events with times: OUT submits (with their replies) and control transfers.
    #[derive(Debug)]
    enum Raw {
        Out {
            t: u64,
            data: Vec<u8>,
            reply: Option<Vec<u8>>,
        },
        Ctrl {
            t: u64,
            setup: [u8; 8],
            data: Vec<u8>,
        },
        Bulk {
            t: u64,
            endpoint: u8,
            data: Vec<u8>,
            complete: bool,
        },
    }
    let mut raw: Vec<Raw> = Vec::new();
    let mut awaiting_reply: Vec<usize> = Vec::new();
    let mut pending_ctrl_in: Option<usize> = None;
    for t in transfers
        .iter()
        .filter(|t| t.device == device && t.ts_us >= from_us && t.ts_us < to_us)
    {
        match (t.kind, t.endpoint, t.is_completion) {
            (TransferType::Bulk, EP_CMD_OUT, false) if !t.data.is_empty() => {
                let wants = has_reads(&t.data);
                raw.push(Raw::Out {
                    t: t.ts_us,
                    data: t.data.clone(),
                    reply: None,
                });
                if wants {
                    awaiting_reply.push(raw.len() - 1);
                }
            }
            (TransferType::Bulk, EP_RASTER, false) if !t.data.is_empty() => {
                raw.push(Raw::Bulk {
                    t: t.ts_us,
                    endpoint: EP_RASTER,
                    data: t.data.clone(),
                    complete: !t.is_truncated(),
                });
            }
            (TransferType::Bulk, EP_CMD_IN, true) if !t.data.is_empty() => {
                if !awaiting_reply.is_empty() {
                    let i = awaiting_reply.remove(0);
                    if let Raw::Out { reply, .. } = &mut raw[i] {
                        *reply = Some(t.data.clone());
                    }
                }
            }
            (TransferType::Control, _, false) if t.data.len() >= 8 => {
                let setup: [u8; 8] = t.data[..8].try_into().unwrap();
                // Skip standard requests (descriptors): only vendor/class traffic matters.
                if setup[0] & 0x60 == 0 {
                    continue;
                }
                raw.push(Raw::Ctrl {
                    t: t.ts_us,
                    setup,
                    data: t.data[8..].to_vec(),
                });
                if setup[0] & 0x80 != 0 {
                    pending_ctrl_in = Some(raw.len() - 1);
                }
            }
            (TransferType::Control, _, true) if t.direction == Direction::In => {
                if let Some(i) = pending_ctrl_in.take()
                    && let Raw::Ctrl { data, .. } = &mut raw[i]
                {
                    *data = t.data.clone();
                }
            }
            _ => {}
        }
    }

    // 2. Collapse identical read-only runs into polls; add sleeps for long pauses.
    let mut steps = Vec::new();
    let mut last_t: Option<u64> = None;
    let mut i = 0;
    while i < raw.len() {
        let t = match &raw[i] {
            Raw::Out { t, .. } | Raw::Ctrl { t, .. } | Raw::Bulk { t, .. } => *t,
        };
        if let Some(prev) = last_t {
            let gap = t.saturating_sub(prev);
            if gap >= MIN_SLEEP_US {
                steps.push(Step::Sleep {
                    ms: gap.min(MAX_SLEEP_US) / 1000,
                });
            }
        }
        match &raw[i] {
            Raw::Bulk {
                endpoint,
                data,
                complete,
                ..
            } => {
                steps.push(Step::Bulk {
                    endpoint: *endpoint,
                    data: data.clone(),
                    complete: *complete,
                });
                last_t = Some(t);
                i += 1;
            }
            Raw::Ctrl { setup, data, .. } => {
                steps.push(Step::Ctrl {
                    setup: *setup,
                    data: data.clone(),
                });
                last_t = Some(t);
                i += 1;
            }
            Raw::Out { data, reply, .. } => {
                // Count how many following raw events repeat this exact read-only transfer.
                let mut j = i + 1;
                if read_only(data) {
                    while j < raw.len() {
                        match &raw[j] {
                            Raw::Out { data: d2, .. } if d2 == data => j += 1,
                            _ => break,
                        }
                    }
                }
                if j - i >= 3 {
                    let (end_t, until) = match &raw[j - 1] {
                        Raw::Out { t, reply, .. } => (*t, reply.clone().unwrap_or_default()),
                        _ => unreachable!(),
                    };
                    let dur_ms = end_t.saturating_sub(t) / 1000;
                    // Bits that differed from the final reply at any point in the wait.
                    let mut mask = vec![0u8; until.len()];
                    for r in &raw[i..j] {
                        if let Raw::Out { reply: Some(r), .. } = r {
                            for (m, (a, b)) in mask.iter_mut().zip(r.iter().zip(&until)) {
                                *m |= a ^ b;
                            }
                        }
                    }
                    if mask.iter().all(|&m| m == 0) {
                        // The reply never changed: the driver was waiting out a
                        // move on a timer while reading status. Reproduce the time.
                        steps.push(Step::Sleep {
                            ms: dur_ms.min(MAX_TIMED_WAIT_MS),
                        });
                        last_t = Some(end_t);
                        i = j;
                        continue;
                    }
                    steps.push(Step::Poll {
                        data: data.clone(),
                        until,
                        mask,
                        timeout_ms: (dur_ms * 3).max(5_000),
                        captured_repeats: j - i,
                    });
                    last_t = Some(end_t);
                    i = j;
                } else {
                    steps.push(Step::Out {
                        data: data.clone(),
                        reply: reply.clone(),
                    });
                    last_t = Some(t);
                    i += 1;
                }
            }
        }
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(t: u64, data: &[u8]) -> Transfer {
        Transfer {
            ts_us: t,
            bus: 1,
            device: 4,
            endpoint: EP_CMD_OUT,
            kind: TransferType::Bulk,
            direction: Direction::Out,
            is_completion: false,
            status: 0,
            data: data.to_vec(),
            orig_len: data.len(),
        }
    }
    fn inp(t: u64, data: &[u8]) -> Transfer {
        Transfer {
            endpoint: EP_CMD_IN,
            direction: Direction::In,
            is_completion: true,
            ..out(t, data)
        }
    }

    #[test]
    fn writes_pass_through_and_polls_collapse() {
        let rd = [0x00, 0x0f, 0x40, 0x81];
        let tr = vec![
            out(0, &[0x11, 0x08, 0x40, 0x80]),
            out(10, &rd),
            inp(11, &[0x19, 0x0f, 0x40, 0x81]),
            out(20, &rd),
            inp(21, &[0x19, 0x0f, 0x40, 0x81]),
            out(100_000, &rd),
            inp(100_001, &[0x10, 0x0f, 0x40, 0x81]),
            out(100_010, &[0xc0, 0x0b, 0x40, 0x80]),
        ];
        let s = extract(&tr, 4, 0, u64::MAX);
        assert_eq!(
            s[0],
            Step::Out {
                data: vec![0x11, 0x08, 0x40, 0x80],
                reply: None
            }
        );
        match &s[1] {
            Step::Poll {
                until,
                captured_repeats,
                ..
            } => {
                assert_eq!(until, &vec![0x10, 0x0f, 0x40, 0x81]);
                assert!(poll_satisfied(
                    &[0x12, 0x0f, 0x40, 0x81],
                    until,
                    &[0x09, 0, 0, 0]
                ));
                assert_eq!(*captured_repeats, 3);
            }
            other => panic!("expected poll, got {other:?}"),
        }
        assert_eq!(
            s.last(),
            Some(&Step::Out {
                data: vec![0xc0, 0x0b, 0x40, 0x80],
                reply: None
            })
        );
    }

    #[test]
    fn constant_status_runs_become_timed_waits() {
        let rd = [0x00, 0x0f, 0x40, 0x81];
        let st = [0x10, 0x0f, 0x40, 0x81];
        let tr = vec![
            out(0, &rd),
            inp(1, &st),
            out(10_000, &rd),
            inp(10_001, &st),
            out(20_000, &rd),
            inp(20_001, &st),
            out(400_000, &rd),
            inp(400_001, &st),
        ];
        let s = extract(&tr, 4, 0, u64::MAX);
        assert_eq!(s, vec![Step::Sleep { ms: 400 }]);
    }

    #[test]
    fn long_gaps_become_sleeps_and_window_filters() {
        let tr = vec![
            out(0, &[1, 0, 0x40, 0x80]),
            out(500_000, &[2, 0, 0x40, 0x80]),
            out(9_000_000, &[3, 0, 0x40, 0x80]),
        ];
        let s = extract(&tr, 4, 0, 1_000_000);
        assert_eq!(s.len(), 3);
        assert_eq!(s[1], Step::Sleep { ms: 500 });
    }
}
