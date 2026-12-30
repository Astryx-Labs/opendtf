//! Board protocol for the M1630 Pro control board.
//!
//! This crate is **pure**: it turns typed commands into bytes and bytes into
//! typed responses. It never does I/O. Every message here must be backed by
//! `docs/protocol/PROTOCOL.md`, which in turn cites a capture. Until phase 3,
//! this crate holds only the transport abstraction and the safety types.

pub mod display;
pub mod escp;
pub mod job;
pub mod mode;
pub mod model;
pub mod motion;
pub mod netfind;
pub mod paper;
pub mod pass;
pub mod printers;
pub mod profile;
pub mod regs;
pub mod startup;
pub mod startup_m1630;
pub mod version;
pub mod weave;

use std::time::Duration;

/// Cypress Semiconductor USB vendor ID (from the public `cyusb3.inf`).
pub const CYPRESS_VID: u16 = 0x04B4;

/// PID the FX3 ROM bootloader enumerates with when no firmware is loaded.
/// If the printer shows up with this PID, the host must upload firmware first
/// (see docs/SCOPE.md, risk #2).
pub const FX3_BOOTLOADER_PID: u16 = 0x00F3;

/// Byte-level link to the board. Implemented by real USB (`opendtf-usb`),
/// capture-file mocks and dry-run loggers.
pub trait Transport {
    type Error: std::error::Error + Send + Sync + 'static;

    /// Write `data` to a bulk OUT endpoint.
    fn bulk_out(&mut self, endpoint: u8, data: &[u8], timeout: Duration)
    -> Result<(), Self::Error>;

    /// Read up to `max_len` bytes from a bulk IN endpoint.
    fn bulk_in(
        &mut self,
        endpoint: u8,
        max_len: usize,
        timeout: Duration,
    ) -> Result<Vec<u8>, Self::Error>;
}

/// A transport that records everything written and never touches hardware.
/// Use it for `--dry-run` and in tests.
#[derive(Debug, Default)]
pub struct DryRun {
    pub writes: Vec<(u8, Vec<u8>)>,
}

#[derive(Debug, thiserror::Error)]
#[error("dry-run transport cannot read")]
pub struct DryRunReadError;

impl Transport for DryRun {
    type Error = DryRunReadError;

    fn bulk_out(&mut self, endpoint: u8, data: &[u8], _t: Duration) -> Result<(), Self::Error> {
        self.writes.push((endpoint, data.to_vec()));
        Ok(())
    }

    fn bulk_in(&mut self, _e: u8, _m: usize, _t: Duration) -> Result<Vec<u8>, Self::Error> {
        Err(DryRunReadError)
    }
}

/// Proof that a human confirmed a physically risky action (carriage motion,
/// head cleaning, replaying captured traffic). Commands that can damage the
/// machine take this as an argument, so the risk shows up in every API that
/// leads to them.
#[derive(Debug, Clone, Copy)]
pub struct OperatorConfirmed(());

impl OperatorConfirmed {
    /// Call this only directly after the user explicitly agreed, e.g. by
    /// passing `--i-am-at-the-printer` on the CLI or clicking a confirm dialog.
    pub fn acknowledge() -> Self {
        Self(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dry_run_records_writes() {
        let mut t = DryRun::default();
        t.bulk_out(0x01, &[1, 2, 3], Duration::from_millis(10))
            .unwrap();
        assert_eq!(t.writes, vec![(0x01, vec![1, 2, 3])]);
        assert!(t.bulk_in(0x81, 64, Duration::ZERO).is_err());
    }
}
