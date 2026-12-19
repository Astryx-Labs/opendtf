//! Decode USBPcap and usbmon packet headers into transfers.

use crate::{CaptureError, RawPacket};

pub const LINKTYPE_USBPCAP: u32 = 249;
pub const LINKTYPE_USB_LINUX_MMAPPED: u32 = 220;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferType {
    Isochronous,
    Interrupt,
    Control,
    Bulk,
    Other(u8),
}

impl From<u8> for TransferType {
    fn from(v: u8) -> Self {
        match v {
            0 => Self::Isochronous,
            1 => Self::Interrupt,
            2 => Self::Control,
            3 => Self::Bulk,
            o => Self::Other(o),
        }
    }
}

/// Data direction from the host's point of view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Host → device.
    Out,
    /// Device → host.
    In,
}

/// One USB transfer event with its payload.
#[derive(Debug, Clone)]
pub struct Transfer {
    pub ts_us: u64,
    pub bus: u16,
    pub device: u16,
    /// Endpoint address including the direction bit (0x80 = IN).
    pub endpoint: u8,
    pub kind: TransferType,
    pub direction: Direction,
    /// True for a completion (device → host event), false for a submission.
    pub is_completion: bool,
    /// Status reported by the capture layer (0 = success).
    pub status: i64,
    /// Captured payload. May be shorter than `orig_len` when the capture's
    /// snap length cut it off.
    pub data: Vec<u8>,
    /// Payload length on the wire.
    pub orig_len: usize,
}

impl Transfer {
    /// True when the capture cut this payload short.
    pub fn is_truncated(&self) -> bool {
        self.data.len() < self.orig_len
    }
}

/// Decode raw packets. Packets of other link types return an error.
pub fn decode(packets: &[RawPacket]) -> Result<Vec<Transfer>, CaptureError> {
    packets.iter().map(decode_one).collect()
}

fn decode_one(p: &RawPacket) -> Result<Transfer, CaptureError> {
    match p.linktype {
        LINKTYPE_USBPCAP => decode_usbpcap(p),
        LINKTYPE_USB_LINUX_MMAPPED => decode_usbmon(p),
        other => Err(CaptureError::UnsupportedLinkType(other)),
    }
}

fn le16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}
fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

/// USBPcap header (little-endian, packed):
/// headerLen u16 | irpId u64 | status u32 | function u16 | info u8 |
/// bus u16 | device u16 | endpoint u8 | transfer u8 | dataLength u32
fn decode_usbpcap(p: &RawPacket) -> Result<Transfer, CaptureError> {
    let b = &p.data;
    if b.len() < 27 {
        return Err(CaptureError::Malformed("USBPcap header"));
    }
    let header_len = le16(b, 0) as usize;
    let status = le32(b, 10) as i64;
    let info = b[16];
    let bus = le16(b, 17);
    let device = le16(b, 19);
    let endpoint = b[21];
    let kind = TransferType::from(b[22]);
    let data_len = le32(b, 23) as usize;
    let start = header_len.min(b.len());
    let data = b[start..(header_len + data_len).min(b.len())].to_vec();
    Ok(Transfer {
        ts_us: p.ts_us,
        bus,
        device,
        endpoint,
        kind,
        direction: if endpoint & 0x80 != 0 {
            Direction::In
        } else {
            Direction::Out
        },
        is_completion: info & 0x01 != 0,
        status,
        data,
        orig_len: data_len,
    })
}

/// Linux usbmon mmapped header, 64 bytes, host byte order (little-endian on
/// all common capture hosts):
/// id u64 | type u8 ('S','C','E') | xfer_type u8 | epnum u8 | devnum u8 |
/// busnum u16 | flag_setup u8 | flag_data u8 | ts_sec i64 | ts_usec i32 |
/// status i32 | length u32 | len_cap u32 | setup [8] | interval i32 |
/// start_frame i32 | xfer_flags u32 | ndesc u32
fn decode_usbmon(p: &RawPacket) -> Result<Transfer, CaptureError> {
    let b = &p.data;
    if b.len() < 64 {
        return Err(CaptureError::Malformed("usbmon header"));
    }
    let event = b[8];
    let endpoint = b[10];
    let length = le32(b, 32) as usize;
    let len_cap = le32(b, 36) as usize;
    let data = b[64..(64 + len_cap).min(b.len())].to_vec();
    Ok(Transfer {
        ts_us: p.ts_us,
        bus: le16(b, 12),
        device: b[11] as u16,
        endpoint,
        kind: TransferType::from(b[9]),
        direction: if endpoint & 0x80 != 0 {
            Direction::In
        } else {
            Direction::Out
        },
        is_completion: event == b'C',
        status: le32(b, 28) as i32 as i64,
        data,
        orig_len: length.max(len_cap),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::container::{read_capture, tests::make_pcap};

    fn usbpcap_packet(endpoint: u8, info: u8, payload: &[u8]) -> Vec<u8> {
        let mut h = Vec::new();
        h.extend_from_slice(&27u16.to_le_bytes());
        h.extend_from_slice(&0xdeadu64.to_le_bytes());
        h.extend_from_slice(&0u32.to_le_bytes());
        h.extend_from_slice(&0x0009u16.to_le_bytes()); // URB_FUNCTION_BULK_OR_INTERRUPT_TRANSFER
        h.push(info);
        h.extend_from_slice(&1u16.to_le_bytes());
        h.extend_from_slice(&5u16.to_le_bytes());
        h.push(endpoint);
        h.push(3); // bulk
        h.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        h.extend_from_slice(payload);
        h
    }

    #[test]
    fn decodes_usbpcap_bulk_out() {
        let pkt = usbpcap_packet(0x01, 0, &[0xAA, 0xBB]);
        let file = make_pcap(LINKTYPE_USBPCAP, &[&pkt]);
        let t = decode(&read_capture(&file).unwrap()).unwrap();
        assert_eq!(t[0].kind, TransferType::Bulk);
        assert_eq!(t[0].direction, Direction::Out);
        assert_eq!(t[0].device, 5);
        assert!(!t[0].is_completion);
        assert_eq!(t[0].data, vec![0xAA, 0xBB]);
    }

    #[test]
    fn keeps_truncated_usbpcap_payload() {
        let mut pkt = usbpcap_packet(0x01, 0, &[1, 2, 3, 4]);
        pkt[23..27].copy_from_slice(&1000u32.to_le_bytes()); // wire length 1000, 4 captured
        let file = make_pcap(LINKTYPE_USBPCAP, &[&pkt]);
        let t = decode(&read_capture(&file).unwrap()).unwrap();
        assert_eq!(t[0].data, vec![1, 2, 3, 4]);
        assert_eq!(t[0].orig_len, 1000);
        assert!(t[0].is_truncated());
    }

    #[test]
    fn decodes_usbmon_bulk_in_completion() {
        let mut h = vec![0u8; 64];
        h[8] = b'C';
        h[9] = 3;
        h[10] = 0x81;
        h[11] = 7;
        h[12..14].copy_from_slice(&2u16.to_le_bytes());
        h[36..40].copy_from_slice(&3u32.to_le_bytes());
        h.extend_from_slice(&[1, 2, 3]);
        let file = make_pcap(LINKTYPE_USB_LINUX_MMAPPED, &[&h]);
        let t = decode(&read_capture(&file).unwrap()).unwrap();
        assert_eq!(t[0].direction, Direction::In);
        assert!(t[0].is_completion);
        assert_eq!((t[0].bus, t[0].device), (2, 7));
        assert_eq!(t[0].data, vec![1, 2, 3]);
    }
}
