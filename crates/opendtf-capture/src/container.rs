//! Minimal pcap / pcapng container reader (little- and big-endian).

use crate::CaptureError;

/// One captured packet with the link type of its interface.
#[derive(Debug, Clone)]
pub struct RawPacket {
    pub linktype: u32,
    /// Timestamp in microseconds (pcapng: assumes the default resolution).
    pub ts_us: u64,
    pub data: Vec<u8>,
}

/// Read every packet from a pcap or pcapng byte buffer.
pub fn read_capture(buf: &[u8]) -> Result<Vec<RawPacket>, CaptureError> {
    if buf.len() < 4 {
        return Err(CaptureError::UnknownFormat);
    }
    match buf[0..4] {
        [0xd4, 0xc3, 0xb2, 0xa1] => read_pcap(buf, false, false),
        [0xa1, 0xb2, 0xc3, 0xd4] => read_pcap(buf, true, false),
        [0x4d, 0x3c, 0xb2, 0xa1] => read_pcap(buf, false, true),
        [0xa1, 0xb2, 0x3c, 0x4d] => read_pcap(buf, true, true),
        [0x0a, 0x0d, 0x0d, 0x0a] => read_pcapng(buf),
        _ => Err(CaptureError::UnknownFormat),
    }
}

#[derive(Clone, Copy)]
struct Endian(bool); // true = big-endian

impl Endian {
    fn u16(self, b: &[u8], at: usize) -> Result<u16, CaptureError> {
        let s: [u8; 2] = b
            .get(at..at + 2)
            .ok_or(CaptureError::Malformed("u16"))?
            .try_into()
            .unwrap();
        Ok(if self.0 {
            u16::from_be_bytes(s)
        } else {
            u16::from_le_bytes(s)
        })
    }
    fn u32(self, b: &[u8], at: usize) -> Result<u32, CaptureError> {
        let s: [u8; 4] = b
            .get(at..at + 4)
            .ok_or(CaptureError::Malformed("u32"))?
            .try_into()
            .unwrap();
        Ok(if self.0 {
            u32::from_be_bytes(s)
        } else {
            u32::from_le_bytes(s)
        })
    }
}

fn read_pcap(buf: &[u8], be: bool, nanos: bool) -> Result<Vec<RawPacket>, CaptureError> {
    let e = Endian(be);
    let linktype = e.u32(buf, 20)? & 0x0FFF_FFFF;
    let mut out = Vec::new();
    let mut at = 24;
    while at + 16 <= buf.len() {
        let sec = e.u32(buf, at)? as u64;
        let frac = e.u32(buf, at + 4)? as u64;
        let incl = e.u32(buf, at + 8)? as usize;
        let start = at + 16;
        let data = buf
            .get(start..start + incl)
            .ok_or(CaptureError::Malformed("pcap record"))?;
        let ts_us = sec * 1_000_000 + if nanos { frac / 1000 } else { frac };
        out.push(RawPacket {
            linktype,
            ts_us,
            data: data.to_vec(),
        });
        at = start + incl;
    }
    Ok(out)
}

fn read_pcapng(buf: &[u8]) -> Result<Vec<RawPacket>, CaptureError> {
    const SHB: u32 = 0x0A0D_0D0A;
    const IDB: u32 = 1;
    const EPB: u32 = 6;
    const SPB: u32 = 3;

    let mut out = Vec::new();
    let mut e = Endian(false);
    let mut linktypes: Vec<u32> = Vec::new();
    let mut at = 0;
    while at + 12 <= buf.len() {
        // The SHB byte-order magic decides endianness for its section.
        if buf[at..at + 4] == [0x0a, 0x0d, 0x0d, 0x0a] {
            let magic = buf
                .get(at + 8..at + 12)
                .ok_or(CaptureError::Malformed("shb"))?;
            e = Endian(magic == [0x1a, 0x2b, 0x3c, 0x4d]);
            linktypes.clear();
        }
        let block_type = e.u32(buf, at)?;
        let len = e.u32(buf, at + 4)? as usize;
        if len < 12 || at + len > buf.len() {
            return Err(CaptureError::Malformed("pcapng block length"));
        }
        let body = &buf[at + 8..at + len - 4];
        match block_type {
            SHB => {}
            IDB => linktypes.push(e.u16(body, 0)? as u32),
            EPB => {
                let iface = e.u32(body, 0)? as usize;
                let ts = ((e.u32(body, 4)? as u64) << 32) | e.u32(body, 8)? as u64;
                let cap = e.u32(body, 12)? as usize;
                let data = body
                    .get(20..20 + cap)
                    .ok_or(CaptureError::Malformed("epb data"))?;
                let linktype = *linktypes
                    .get(iface)
                    .ok_or(CaptureError::Malformed("epb iface"))?;
                out.push(RawPacket {
                    linktype,
                    ts_us: ts,
                    data: data.to_vec(),
                });
            }
            SPB => {
                let linktype = *linktypes
                    .first()
                    .ok_or(CaptureError::Malformed("spb iface"))?;
                let orig = e.u32(body, 0)? as usize;
                let data = &body[4..(4 + orig).min(body.len())];
                out.push(RawPacket {
                    linktype,
                    ts_us: 0,
                    data: data.to_vec(),
                });
            }
            _ => {}
        }
        at += len;
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Build a little-endian classic pcap file from (linktype, packets).
    pub fn make_pcap(linktype: u32, packets: &[&[u8]]) -> Vec<u8> {
        let mut f = vec![0xd4, 0xc3, 0xb2, 0xa1, 2, 0, 4, 0];
        f.extend_from_slice(&[0; 8]);
        f.extend_from_slice(&65535u32.to_le_bytes());
        f.extend_from_slice(&linktype.to_le_bytes());
        for (i, p) in packets.iter().enumerate() {
            f.extend_from_slice(&(i as u32).to_le_bytes());
            f.extend_from_slice(&0u32.to_le_bytes());
            f.extend_from_slice(&(p.len() as u32).to_le_bytes());
            f.extend_from_slice(&(p.len() as u32).to_le_bytes());
            f.extend_from_slice(p);
        }
        f
    }

    #[test]
    fn reads_classic_pcap() {
        let file = make_pcap(249, &[b"abc", b"de"]);
        let pkts = read_capture(&file).unwrap();
        assert_eq!(pkts.len(), 2);
        assert_eq!(pkts[0].linktype, 249);
        assert_eq!(pkts[1].data, b"de");
        assert_eq!(pkts[1].ts_us, 1_000_000);
    }

    #[test]
    fn reads_pcapng() {
        fn block(t: u32, body: &[u8]) -> Vec<u8> {
            let mut body = body.to_vec();
            while !body.len().is_multiple_of(4) {
                body.push(0);
            }
            let len = (body.len() + 12) as u32;
            let mut b = t.to_le_bytes().to_vec();
            b.extend_from_slice(&len.to_le_bytes());
            b.extend_from_slice(&body);
            b.extend_from_slice(&len.to_le_bytes());
            b
        }
        let mut shb = 0x1a2b_3c4du32.to_le_bytes().to_vec();
        shb.extend_from_slice(&[1, 0, 0, 0]);
        shb.extend_from_slice(&u64::MAX.to_le_bytes());
        let mut idb = 220u16.to_le_bytes().to_vec();
        idb.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        let mut epb = Vec::new();
        for v in [0u32, 0, 42, 3, 3] {
            epb.extend_from_slice(&v.to_le_bytes());
        }
        epb.extend_from_slice(b"xyz");

        let mut file = block(0x0A0D_0D0A, &shb);
        file.extend(block(1, &idb));
        file.extend(block(6, &epb));

        let pkts = read_capture(&file).unwrap();
        assert_eq!(pkts.len(), 1);
        assert_eq!(pkts[0].linktype, 220);
        assert_eq!(pkts[0].ts_us, 42);
        assert_eq!(pkts[0].data, b"xyz");
    }
}
