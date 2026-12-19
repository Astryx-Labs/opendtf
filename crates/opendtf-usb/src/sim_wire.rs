//! The simulated board ([`crate::maint::sim::Sim`]) behind the real wire
//! protocol, so a [`Printer`] runs its print, pause/cancel, jog and feed
//! code against it unchanged: register ops on EP 0x02 (`[v][lo][hi][80|81]`)
//! with replies on EP 0x82, raster data on EP 0x01, panel frames as control
//! transfers, and the virtual clock for every wait. Never touches USB.
//!
//! The simulator checks its rules independently of the code under test and
//! records breaks in `Sim::violations`.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use opendtf_protocol::display::LINE_SETUP;
use opendtf_protocol::motion::Limits;

use crate::maint::MaintIo;
use crate::maint::sim::Sim;
use crate::one_pass::EP_RASTER;
use crate::printer::{EP_CMD_IN, EP_CMD_OUT, Printer};
use crate::{UsbError, Wire};

/// A shared handle on the simulator: the [`Printer`] owns one end, the test
/// (or the CLI dry run) keeps the other to look at the result.
pub type SimHandle = Arc<Mutex<Sim>>;

pub struct SimWire {
    sim: SimHandle,
    replies: VecDeque<Vec<u8>>,
    panel: [String; 4],
}

impl SimWire {
    pub fn new(sim: SimHandle) -> Self {
        Self {
            sim,
            replies: VecDeque::new(),
            panel: Default::default(),
        }
    }

    fn sim(&self) -> MutexGuard<'_, Sim> {
        self.sim.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn err(e: crate::printer::PrinterError) -> UsbError {
    UsbError::Io(std::io::Error::other(e.to_string()))
}

impl Wire for SimWire {
    fn bulk_out(&mut self, endpoint: u8, data: &[u8], _t: Duration) -> Result<(), UsbError> {
        match endpoint {
            EP_CMD_OUT => {
                if !data.len().is_multiple_of(4) || data.is_empty() {
                    return Err(UsbError::Io(std::io::Error::other(format!(
                        "command transfer of {} bytes",
                        data.len()
                    ))));
                }
                let mut sim = self.sim.lock().unwrap_or_else(|e| e.into_inner());
                let mut writes = Vec::new();
                for op in data.chunks(4) {
                    let addr = u16::from_le_bytes([op[1], op[2]]);
                    match op[3] {
                        0x80 => writes.push((addr, op[0])),
                        0x81 => {
                            if !writes.is_empty() {
                                sim.wr(&std::mem::take(&mut writes)).map_err(err)?;
                            }
                            let v = sim.rd(addr).map_err(err)?;
                            self.replies.push_back(vec![v, op[1], op[2], 0x81]);
                        }
                        o => {
                            return Err(UsbError::Io(std::io::Error::other(format!(
                                "unknown op {o:#04x}"
                            ))));
                        }
                    }
                }
                if !writes.is_empty() {
                    sim.wr(&writes).map_err(err)?;
                }
                Ok(())
            }
            EP_RASTER => {
                let mut sim = self.sim();
                sim.op().map_err(err)?;
                sim.raster(data.len());
                Ok(())
            }
            e => Err(UsbError::Io(std::io::Error::other(format!(
                "bulk OUT to endpoint {e:#04x}"
            )))),
        }
    }

    fn bulk_out_end(&mut self, endpoint: u8, data: &[u8], t: Duration) -> Result<(), UsbError> {
        self.bulk_out(endpoint, data, t)
    }

    fn bulk_in(&mut self, endpoint: u8, _max: usize, _t: Duration) -> Result<Vec<u8>, UsbError> {
        if endpoint != EP_CMD_IN {
            return Err(UsbError::Io(std::io::Error::other("bulk IN endpoint")));
        }
        match self.replies.pop_front() {
            Some(r) => Ok(r),
            // Nothing queued: the real board times out.
            None => Ok(Vec::new()),
        }
    }

    fn control(&mut self, setup: [u8; 8], data: &[u8], _t: Duration) -> Result<Vec<u8>, UsbError> {
        let mut sim = self.sim.lock().unwrap_or_else(|e| e.into_inner());
        sim.op().map_err(err)?;
        if setup[0] & 0x80 != 0 {
            return Ok(vec![0; 17]);
        }
        if setup == LINE_SETUP && data.len() == 26 {
            let line = (data[6] & 3) as usize;
            self.panel[line] = String::from_utf8_lossy(&data[9..25]).to_string();
            if line == 3 {
                let lines = self.panel.clone();
                sim.panel([&lines[0], &lines[1], &lines[2], &lines[3]]);
            }
        }
        Ok(Vec::new())
    }

    fn sleep(&mut self, d: Duration) {
        self.sim().pause(d.as_millis() as u64);
    }

    fn now(&self) -> Duration {
        Duration::from_millis(self.sim().now_ms())
    }
}

/// A [`Printer`] on a fresh simulated board (started up, capped, carriage
/// at home), with print limits for `max_travel`. Returns the printer and the
/// handle to inspect the simulator.
pub fn sim_printer(max_travel: i32) -> (Printer, SimHandle) {
    let sim: SimHandle = Arc::new(Mutex::new(Sim::printing(max_travel)));
    let limits: Limits = opendtf_protocol::motion::print_limits(max_travel);
    let p = Printer::with_wire(Box::new(SimWire::new(sim.clone())), limits);
    (p, sim)
}
