//! Replays a start-up [`Script`] (extracted from the user's own capture) on
//! the board. Shared by `opendtf init` and the desktop app.
//!
//! Behaviour (unchanged from the original CLI `init`):
//! * `Out`: send on EP 0x02; every transfer that contains a read consumes
//!   exactly one reply from EP 0x82 (recorded or not), and replies that
//!   differ from the capture are reported, not fatal.
//! * `Poll`: repeat the read every 5 ms until the masked reply matches, or
//!   fail after the step's timeout.
//! * `Sleep`: wait.
//! * `Ctrl`: sent only with [`RunOptions::with_auth`].
//! * `Bulk`: never; [`validate`] refuses the whole script first.

use std::time::{Duration, Instant};

pub use opendtf_protocol::startup::{
    Decision, Refusal, Script, Step, default_script_path, needs_startup, poll_satisfied, validate,
};
use opendtf_protocol::startup::{has_reads, weight};

use crate::printer::{EP_CMD_IN, EP_CMD_OUT, Printer};
use crate::{UsbError, Wire};

const TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, thiserror::Error)]
pub enum StartupError {
    #[error(transparent)]
    Refused(#[from] Refusal),
    #[error("step {step}: {source}")]
    Usb { step: usize, source: UsbError },
    #[error(
        "step {step}: waited {timeout_ms} ms for {until:02x?}, board still answers {got:02x?}. Stopped."
    )]
    PollTimeout {
        step: usize,
        timeout_ms: u64,
        until: Vec<u8>,
        got: Vec<u8>,
    },
    #[error("start-up done, but capping the head failed: {0}")]
    Cap(String),
}

/// The three things a replay does on the wire. Implemented by every [`Wire`];
/// tests use a fake.
pub trait Link {
    fn send(&mut self, data: &[u8]) -> Result<(), UsbError>;
    fn reply(&mut self) -> Result<Vec<u8>, UsbError>;
    fn control(&mut self, setup: [u8; 8], data: &[u8]) -> Result<(), UsbError>;
}

impl<W: Wire + ?Sized> Link for W {
    fn send(&mut self, data: &[u8]) -> Result<(), UsbError> {
        self.bulk_out(EP_CMD_OUT, data, TIMEOUT)
    }
    fn reply(&mut self) -> Result<Vec<u8>, UsbError> {
        self.bulk_in(EP_CMD_IN, 512, TIMEOUT)
    }
    fn control(&mut self, setup: [u8; 8], data: &[u8]) -> Result<(), UsbError> {
        let payload: &[u8] = if setup[0] & 0x80 == 0 { data } else { &[] };
        Wire::control(self, setup, payload, TIMEOUT).map(|_| ())
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct RunOptions {
    /// Also replay the vendor control (authentication) exchanges.
    pub with_auth: bool,
}

/// Progress reports from [`run`].
#[derive(Debug, Clone)]
pub enum Event<'a> {
    /// Stale replies from an earlier session were discarded before starting.
    Drained(usize),
    /// Step `step` (0-based) of `total` is done; `fraction` is the estimated
    /// share of the run time elapsed (0..=1).
    Step {
        step: usize,
        total: usize,
        fraction: f32,
    },
    /// A reply differed from what the vendor driver saw (not an error).
    Mismatch {
        step: usize,
        got: &'a [u8],
        expected: &'a [u8],
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Report {
    /// Register transfers sent (Out steps and completed polls).
    pub sent: usize,
    pub mismatches: usize,
    pub elapsed: Duration,
}

/// Validate, drop stale replies, then replay `script` on an open printer.
pub fn run(
    printer: &mut Printer,
    script: &Script,
    opts: RunOptions,
    on_event: &mut dyn FnMut(Event),
) -> Result<Report, StartupError> {
    validate(script)?;
    let n = printer.drain();
    if n > 0 {
        on_event(Event::Drained(n));
    }
    printer
        .pump_off()
        .map_err(|e| StartupError::Cap(e.to_string()))?;
    struct Via<'a>(&'a mut dyn Wire);
    impl Link for Via<'_> {
        fn send(&mut self, data: &[u8]) -> Result<(), UsbError> {
            self.0.send(data)
        }
        fn reply(&mut self) -> Result<Vec<u8>, UsbError> {
            self.0.reply()
        }
        fn control(&mut self, setup: [u8; 8], data: &[u8]) -> Result<(), UsbError> {
            Link::control(self.0, setup, data)
        }
    }
    let report = run_on(&mut Via(printer.board_mut()), script, opts, on_event);
    // Pump off whatever the replay did or wherever it stopped.
    printer
        .pump_off()
        .map_err(|e| StartupError::Cap(e.to_string()))?;
    let report = report?;
    // The replayed window leaves the cap station down (head uncapped, seen
    // 2026-12-18), so finish with the vendor's job-end capping step: the
    // printer then idles capped at Ready, and a print job uncaps it.
    printer.drain();
    printer
        .cap()
        .map_err(|e| StartupError::Cap(e.to_string()))?;
    Ok(report)
}

/// Replay on any [`Link`]. Refuses scripts that fail [`validate`] before
/// sending anything.
pub fn run_on(
    link: &mut dyn Link,
    script: &Script,
    opts: RunOptions,
    on_event: &mut dyn FnMut(Event),
) -> Result<Report, StartupError> {
    validate(script)?;
    let started = Instant::now();
    let total_w: u64 = script.steps.iter().map(weight).sum::<u64>().max(1);
    let mut done_w = 0u64;
    let total = script.steps.len();
    let (mut mismatches, mut sent) = (0usize, 0usize);
    let usb = |step: usize| move |source| StartupError::Usb { step, source };
    for (n, s) in script.steps.iter().enumerate() {
        match s {
            Step::Sleep { ms } => std::thread::sleep(Duration::from_millis(*ms)),
            // Unreachable after `validate`; kept explicit so it can never send.
            Step::Bulk { .. } => return Err(Refusal::PrintData(n).into()),
            Step::Ctrl { setup, data } => {
                if opts.with_auth {
                    link.control(*setup, data).map_err(usb(n))?;
                }
            }
            Step::Out { data, reply } => {
                link.send(data).map_err(usb(n))?;
                // Every transfer that contains reads gets a reply, recorded or not.
                if has_reads(data) {
                    let got = link.reply().map_err(usb(n))?;
                    if let Some(expected) = reply.as_ref().filter(|e| **e != got) {
                        mismatches += 1;
                        on_event(Event::Mismatch {
                            step: n,
                            got: &got,
                            expected,
                        });
                    }
                }
                sent += 1;
            }
            Step::Poll {
                data,
                until,
                mask,
                timeout_ms,
                ..
            } => {
                let deadline = Instant::now() + Duration::from_millis(*timeout_ms);
                loop {
                    link.send(data).map_err(usb(n))?;
                    let got = link.reply().map_err(usb(n))?;
                    if poll_satisfied(&got, until, mask) {
                        break;
                    }
                    if Instant::now() > deadline {
                        return Err(StartupError::PollTimeout {
                            step: n,
                            timeout_ms: *timeout_ms,
                            until: until.clone(),
                            got,
                        });
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                sent += 1;
            }
        }
        done_w += weight(s);
        on_event(Event::Step {
            step: n,
            total,
            fraction: (done_w as f64 / total_w as f64).min(1.0) as f32,
        });
    }
    Ok(Report {
        sent,
        mismatches,
        elapsed: started.elapsed(),
    })
}

/// Read the two start-up status registers (`0x400F`, `0x40C0`); read-only.
pub fn read_status(printer: &mut Printer) -> Result<(u8, u8), crate::printer::PrinterError> {
    let v = printer.read(&[0x400F, 0x40C0])?;
    Ok((v[0], v[1]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// Records what was sent and answers from a queue. Never touches USB.
    #[derive(Default)]
    struct Fake {
        sent: Vec<Vec<u8>>,
        replies: VecDeque<Vec<u8>>,
        ctrl: usize,
    }
    impl Link for Fake {
        fn send(&mut self, data: &[u8]) -> Result<(), UsbError> {
            self.sent.push(data.to_vec());
            Ok(())
        }
        fn reply(&mut self) -> Result<Vec<u8>, UsbError> {
            self.replies
                .pop_front()
                .ok_or_else(|| UsbError::Io(std::io::ErrorKind::TimedOut.into()))
        }
        fn control(&mut self, _: [u8; 8], _: &[u8]) -> Result<(), UsbError> {
            self.ctrl += 1;
            Ok(())
        }
    }

    const RD: [u8; 4] = [0x00, 0x0f, 0x40, 0x81];

    fn script(steps: Vec<Step>) -> Script {
        Script {
            device: 4,
            from_ms: 0,
            to_ms: 11_970,
            steps,
        }
    }

    #[test]
    fn refuses_print_data_without_sending_anything() {
        let s = script(vec![
            Step::Out {
                data: vec![1, 0, 0x40, 0x80],
                reply: None,
            },
            Step::Bulk {
                endpoint: 1,
                data: vec![0; 16],
                complete: true,
            },
        ]);
        let mut f = Fake::default();
        let r = run_on(&mut f, &s, RunOptions::default(), &mut |_| {});
        assert!(matches!(
            r,
            Err(StartupError::Refused(Refusal::PrintData(1)))
        ));
        assert!(f.sent.is_empty());
    }

    #[test]
    fn refuses_windows_past_the_startup() {
        let mut s = script(vec![Step::Sleep { ms: 0 }]);
        s.to_ms = 12_600;
        let mut f = Fake::default();
        let r = run_on(&mut f, &s, RunOptions::default(), &mut |_| {});
        assert!(matches!(
            r,
            Err(StartupError::Refused(Refusal::WindowTooLong(_)))
        ));
        assert!(f.sent.is_empty());
    }

    #[test]
    fn one_reply_per_read_polls_and_skipped_auth() {
        let s = script(vec![
            Step::Out {
                data: vec![0x11, 0x08, 0x40, 0x80],
                reply: None,
            },
            Step::Out {
                data: RD.to_vec(),
                reply: Some(vec![0x10, 0x0f, 0x40, 0x81]),
            },
            Step::Ctrl {
                setup: [0x40, 0xEC, 0, 0, 0, 0, 0, 0],
                data: vec![],
            },
            Step::Poll {
                data: RD.to_vec(),
                until: vec![0x13, 0x0f, 0x40, 0x81],
                mask: vec![0x03, 0, 0, 0],
                timeout_ms: 2_000,
                captured_repeats: 5,
            },
            Step::Sleep { ms: 1 },
        ]);
        let mut f = Fake::default();
        // Reply to the read (differs from the capture), then two poll answers.
        f.replies.extend([
            vec![0x11, 0x0f, 0x40, 0x81],
            vec![0x10, 0x0f, 0x40, 0x81],
            vec![0x13, 0x0f, 0x40, 0x81],
        ]);
        let mut mism = 0;
        let mut last = 0.0;
        let r = run_on(&mut f, &s, RunOptions::default(), &mut |e| match e {
            Event::Mismatch { .. } => mism += 1,
            Event::Step { fraction, .. } => last = fraction,
            Event::Drained(_) => {}
        })
        .unwrap();
        assert_eq!(r.sent, 3);
        assert_eq!(r.mismatches, 1);
        assert_eq!(mism, 1);
        assert_eq!(last, 1.0);
        assert_eq!(f.ctrl, 0, "auth exchanges are skipped by default");
        assert!(f.replies.is_empty(), "every reply consumed exactly once");
        assert_eq!(f.sent.len(), 4); // write, read, poll ×2
    }

    #[test]
    fn poll_times_out() {
        let s = script(vec![Step::Poll {
            data: RD.to_vec(),
            until: vec![0x13, 0x0f, 0x40, 0x81],
            mask: vec![0x03, 0, 0, 0],
            timeout_ms: 0,
            captured_repeats: 3,
        }]);
        let mut f = Fake::default();
        f.replies.extend(vec![vec![0x10, 0x0f, 0x40, 0x81]; 2]);
        let r = run_on(&mut f, &s, RunOptions::default(), &mut |_| {});
        assert!(matches!(r, Err(StartupError::PollTimeout { step: 0, .. })));
    }
}
