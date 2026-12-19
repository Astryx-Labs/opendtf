//! Turns USB captures into a list of transfers for protocol research.
//!
//! Supports classic pcap and pcapng containers, with either
//! - `LINKTYPE_USBPCAP` (249): Windows USBPcap / Wireshark, or
//! - `LINKTYPE_USB_LINUX_MMAPPED` (220): Linux usbmon.
//!
//! The header layouts follow the public USBPcap and Linux usbmon docs.

pub mod container;
pub mod startup;
pub mod usb;

pub use container::{RawPacket, read_capture};
pub use usb::{Direction, Transfer, TransferType, decode};

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    #[error("not a pcap or pcapng file")]
    UnknownFormat,
    #[error("truncated or malformed capture: {0}")]
    Malformed(&'static str),
    #[error("unsupported link type {0} (expected 249 USBPcap or 220 usbmon)")]
    UnsupportedLinkType(u32),
    #[error("no register commands for USB device {0} in the capture (wrong --device?)")]
    NoCommands(u16),
}
