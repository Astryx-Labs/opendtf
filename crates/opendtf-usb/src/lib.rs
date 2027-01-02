//! Userspace USB access to the printer board through `nusb`.
//!
//! macOS: IOKit, no kext. Linux: usbfs (needs the udev rule in
//! `packaging/linux`). No vendor driver is involved on either OS.

pub mod control;
pub mod cutter;
pub mod escp;
pub mod jog;
pub mod keys;
pub mod maint;
pub mod one_pass;
pub mod printer;
pub mod sim_wire;
pub mod startup;
pub mod station;
pub mod travel;

use std::io::{BufRead, Write};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use nusb::MaybeFuture;
use nusb::transfer::{Bulk, In, Out};

pub use opendtf_protocol::{CYPRESS_VID, FX3_BOOTLOADER_PID};

#[derive(Debug, thiserror::Error)]
pub enum UsbError {
    #[error("usb: {0}")]
    Nusb(#[from] nusb::Error),
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    #[error("no device {0:04x}:{1:04x} found")]
    NotFound(u16, u16),
}

#[derive(Debug, Clone)]
pub struct EndpointInfo {
    pub address: u8,
    pub transfer_type: String,
    pub max_packet_size: usize,
}

#[derive(Debug, Clone)]
pub struct InterfaceInfo {
    pub number: u8,
    pub alt_setting: u8,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    pub endpoints: Vec<EndpointInfo>,
}

#[derive(Debug, Clone)]
pub struct DeviceReport {
    pub vendor_id: u16,
    pub product_id: u16,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub serial: Option<String>,
    pub speed: Option<String>,
    pub is_fx3_bootloader: bool,
    /// `None` when the descriptors could not be read (e.g. permissions).
    pub interfaces: Option<Vec<InterfaceInfo>>,
    pub open_error: Option<String>,
}

/// List every device with the given vendor ID (Cypress by default) and read
/// its descriptors. This is read-only and never claims an interface.
pub fn probe(vendor_id: u16) -> Result<Vec<DeviceReport>, UsbError> {
    let mut reports = Vec::new();
    for info in nusb::list_devices()
        .wait()?
        .filter(|d| d.vendor_id() == vendor_id)
    {
        let mut r = DeviceReport {
            vendor_id: info.vendor_id(),
            product_id: info.product_id(),
            manufacturer: info.manufacturer_string().map(str::to_owned),
            product: info.product_string().map(str::to_owned),
            serial: info.serial_number().map(str::to_owned),
            speed: info.speed().map(|s| format!("{s:?}")),
            is_fx3_bootloader: info.vendor_id() == CYPRESS_VID
                && info.product_id() == FX3_BOOTLOADER_PID,
            interfaces: None,
            open_error: None,
        };
        match info.open().wait() {
            Ok(dev) => match dev.active_configuration() {
                Ok(cfg) => {
                    let mut ifaces = Vec::new();
                    for alt in cfg.interface_alt_settings() {
                        ifaces.push(InterfaceInfo {
                            number: alt.interface_number(),
                            alt_setting: alt.alternate_setting(),
                            class: alt.class(),
                            subclass: alt.subclass(),
                            protocol: alt.protocol(),
                            endpoints: alt
                                .endpoints()
                                .map(|e| EndpointInfo {
                                    address: e.address(),
                                    transfer_type: format!("{:?}", e.transfer_type()),
                                    max_packet_size: e.max_packet_size(),
                                })
                                .collect(),
                        });
                    }
                    r.interfaces = Some(ifaces);
                }
                Err(e) => r.open_error = Some(e.to_string()),
            },
            Err(e) => r.open_error = Some(e.to_string()),
        }
        reports.push(r);
    }
    Ok(reports)
}

/// An opened board with one claimed interface. Implements the protocol
/// crate's `Transport` trait.
pub struct Board {
    iface: nusb::Interface,
    /// One long-lived reader per IN endpoint. The board answers each register
    /// op in its own short packet; a reader dropped after the first packet
    /// would discard the rest, so readers are kept for the session.
    readers: Vec<(u8, nusb::io::EndpointRead<Bulk>)>,
    /// One long-lived writer per OUT endpoint. Claiming an endpoint for each
    /// write and dropping it after fails on Windows: WinUSB releases the
    /// endpoint only once its transfers' completions have run on the thread
    /// pool, so the next claim can find it "already in use".
    writers: Vec<(u8, nusb::io::EndpointWrite<Bulk>)>,
}

/// How long to keep trying to claim an endpoint that is still being released.
const CLAIM_WAIT: Duration = Duration::from_secs(2);

/// Claim an endpoint, retrying while the platform still holds it from a
/// handle being dropped (WinUSB finishes that on its thread pool).
fn claim<D: nusb::transfer::EndpointDirection>(
    iface: &nusb::Interface,
    endpoint: u8,
) -> Result<nusb::Endpoint<Bulk, D>, UsbError> {
    let start = std::time::Instant::now();
    loop {
        match iface.endpoint::<Bulk, D>(endpoint) {
            Ok(ep) => return Ok(ep),
            Err(e) if e.kind() == nusb::ErrorKind::Busy && start.elapsed() < CLAIM_WAIT => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(e.into()),
        }
    }
}

impl Board {
    pub fn open(vendor_id: u16, product_id: u16, interface: u8) -> Result<Self, UsbError> {
        let info = nusb::list_devices()
            .wait()?
            .find(|d| d.vendor_id() == vendor_id && d.product_id() == product_id)
            .ok_or(UsbError::NotFound(vendor_id, product_id))?;
        let dev = info.open().wait()?;
        let iface = dev.detach_and_claim_interface(interface).wait()?;
        Ok(Self {
            iface,
            readers: Vec::new(),
            writers: Vec::new(),
        })
    }
}

impl Board {
    /// A USB control transfer to the device. `setup` is the raw 8-byte setup
    /// packet; for IN requests the reply is returned, for OUT requests `data`
    /// is sent and an empty vector is returned.
    pub fn control(
        &mut self,
        setup: [u8; 8],
        data: &[u8],
        timeout: Duration,
    ) -> Result<Vec<u8>, UsbError> {
        use nusb::transfer::{ControlIn, ControlOut, ControlType, Recipient};
        let control_type = match (setup[0] >> 5) & 3 {
            0 => ControlType::Standard,
            1 => ControlType::Class,
            _ => ControlType::Vendor,
        };
        let recipient = match setup[0] & 0x1f {
            0 => Recipient::Device,
            1 => Recipient::Interface,
            2 => Recipient::Endpoint,
            _ => Recipient::Other,
        };
        let request = setup[1];
        let value = u16::from_le_bytes([setup[2], setup[3]]);
        let index = u16::from_le_bytes([setup[4], setup[5]]);
        let length = u16::from_le_bytes([setup[6], setup[7]]);
        if setup[0] & 0x80 != 0 {
            let r = self
                .iface
                .control_in(
                    ControlIn {
                        control_type,
                        recipient,
                        request,
                        value,
                        index,
                        length,
                    },
                    timeout,
                )
                .wait()
                .map_err(|e| UsbError::Io(std::io::Error::other(e.to_string())))?;
            Ok(r)
        } else {
            self.iface
                .control_out(
                    ControlOut {
                        control_type,
                        recipient,
                        request,
                        value,
                        index,
                        data,
                    },
                    timeout,
                )
                .wait()
                .map_err(|e| UsbError::Io(std::io::Error::other(e.to_string())))?;
            Ok(Vec::new())
        }
    }
}

impl Board {
    /// Bulk OUT that ENDS the transfer: if the data is an exact multiple of
    /// the max packet size (or empty), a zero-length packet follows. The
    /// board holds a partial 16 KB block until the transfer ends (nozzle
    /// check, 9 675 × 512 bytes, 2026-12-18).
    pub fn bulk_out_end(
        &mut self,
        endpoint: u8,
        data: &[u8],
        timeout: Duration,
    ) -> Result<(), UsbError> {
        self.write(endpoint, data, timeout, true)
    }

    /// Write to an OUT endpoint through its long-lived writer. After a failed
    /// write the writer is dropped (its transfers may be stuck); the next
    /// write claims the endpoint again.
    fn write(
        &mut self,
        endpoint: u8,
        data: &[u8],
        timeout: Duration,
        end: bool,
    ) -> Result<(), UsbError> {
        let idx = match self.writers.iter().position(|(e, _)| *e == endpoint) {
            Some(i) => i,
            None => {
                let ep = claim::<Out>(&self.iface, endpoint)?;
                self.writers.push((endpoint, ep.writer(64 * 1024)));
                self.writers.len() - 1
            }
        };
        let w = &mut self.writers[idx].1;
        // A plain field store in nusb (no system call).
        w.set_write_timeout(timeout);
        let r = w
            .write_all(data)
            .and_then(|()| if end { w.flush_end() } else { w.flush() });
        if r.is_err() {
            self.writers.remove(idx);
        }
        r.map_err(UsbError::from)
    }
}

impl opendtf_protocol::Transport for Board {
    type Error = UsbError;

    fn bulk_out(&mut self, endpoint: u8, data: &[u8], timeout: Duration) -> Result<(), UsbError> {
        self.write(endpoint, data, timeout, false)
    }

    fn bulk_in(
        &mut self,
        endpoint: u8,
        max_len: usize,
        timeout: Duration,
    ) -> Result<Vec<u8>, UsbError> {
        let idx = match self.readers.iter().position(|(e, _)| *e == endpoint) {
            Some(i) => i,
            None => {
                let ep = claim::<In>(&self.iface, endpoint)?;
                self.readers
                    .push((endpoint, ep.reader(512).with_num_transfers(4)));
                self.readers.len() - 1
            }
        };
        let r = &mut self.readers[idx].1;
        // A plain field store in nusb (no system call).
        r.set_read_timeout(timeout);
        // What `read` into a `max_len` buffer returns (the rest of one
        // completed transfer, at most `max_len`), copied straight from the
        // reader's buffer instead of through a zeroed 512-byte one.
        let got = r.fill_buf()?;
        let n = got.len().min(max_len);
        let out = got[..n].to_vec();
        r.consume(n);
        Ok(out)
    }
}

/// What a [`printer::Printer`] needs from the wire: the board's bulk and
/// control endpoints, plus the clock its waits are measured on.
///
/// Implemented by the real [`Board`] (USB, wall clock) and by
/// [`sim_wire::SimWire`] (the simulated board on a virtual clock), so the
/// print, jog and feed code runs unchanged against the simulator in tests.
pub trait Wire: Send {
    fn bulk_out(&mut self, endpoint: u8, data: &[u8], timeout: Duration) -> Result<(), UsbError>;
    /// Bulk OUT that ends the transfer (zero-length packet if needed).
    fn bulk_out_end(
        &mut self,
        endpoint: u8,
        data: &[u8],
        timeout: Duration,
    ) -> Result<(), UsbError>;
    fn bulk_in(
        &mut self,
        endpoint: u8,
        max_len: usize,
        timeout: Duration,
    ) -> Result<Vec<u8>, UsbError>;
    fn control(
        &mut self,
        setup: [u8; 8],
        data: &[u8],
        timeout: Duration,
    ) -> Result<Vec<u8>, UsbError>;
    /// Wait (the simulator advances its virtual clock instead).
    fn sleep(&mut self, d: Duration) {
        std::thread::sleep(d);
    }
    /// Monotonic time since an arbitrary fixed point.
    fn now(&self) -> Duration {
        static EPOCH: OnceLock<Instant> = OnceLock::new();
        EPOCH.get_or_init(Instant::now).elapsed()
    }
}

impl Wire for Board {
    fn bulk_out(&mut self, endpoint: u8, data: &[u8], timeout: Duration) -> Result<(), UsbError> {
        opendtf_protocol::Transport::bulk_out(self, endpoint, data, timeout)
    }
    fn bulk_out_end(
        &mut self,
        endpoint: u8,
        data: &[u8],
        timeout: Duration,
    ) -> Result<(), UsbError> {
        Board::bulk_out_end(self, endpoint, data, timeout)
    }
    fn bulk_in(
        &mut self,
        endpoint: u8,
        max_len: usize,
        timeout: Duration,
    ) -> Result<Vec<u8>, UsbError> {
        opendtf_protocol::Transport::bulk_in(self, endpoint, max_len, timeout)
    }
    fn control(
        &mut self,
        setup: [u8; 8],
        data: &[u8],
        timeout: Duration,
    ) -> Result<Vec<u8>, UsbError> {
        Board::control(self, setup, data, timeout)
    }
}

#[cfg(test)]
mod job_tests;
