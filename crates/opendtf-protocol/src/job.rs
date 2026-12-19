//! Layer-A job format: what the vendor RIP sends to the driver app on
//! TCP 127.0.0.1:9100. Decoded from capture 001 (docs/protocol/PROTOCOL.md §1b).
//!
//! Layout: a 48-byte little-endian header, then `rows × channels × row_bytes`
//! bytes of halftoned dot data, **row-interleaved** (row 0 of every channel,
//! then row 1, …), `bits` bits per pixel, MSB-first (bit order unverified).
//! Channel order: K C M Y W (confirmed by capture 003).
//! 2-bit values seen: 0 = no drop, 2 = small, 3 = large; 1 never occurs.
//! The data is the full-resolution halftone and is **not** split into passes.
//! The driver app does the 8-pass weaving.

/// Magic value of the first u32.
pub const JOB_MAGIC: u32 = 0x5555;
/// Header length in bytes.
pub const JOB_HEADER_LEN: usize = 48;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JobHeader {
    pub dpi_x: u32,
    pub dpi_y: u32,
    /// Bytes per row per channel (pixels × bits, rounded up to 4 bytes).
    pub row_bytes: u32,
    pub rows: u32,
    pub width_px: u32,
    /// Printable width in meters (width_px / dpi_x × 0.0254).
    pub width_m: f32,
    pub channels: u32,
    pub bits: u32,
    pub passes: u32,
    /// +0x28. Value 2 in every capture so far; probably the variable-dot
    /// mode (the mode file says `VSD 2`).
    pub vsd: u32,
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum JobError {
    #[error("job shorter than its {JOB_HEADER_LEN}-byte header")]
    Short,
    #[error("bad magic {0:#x}")]
    Magic(u32),
    #[error("header says {expected} data bytes, file has {actual}")]
    Size { expected: u64, actual: u64 },
    #[error("unsupported bits per pixel {0}")]
    Bits(u32),
}

impl JobHeader {
    pub fn parse(buf: &[u8]) -> Result<Self, JobError> {
        if buf.len() < JOB_HEADER_LEN {
            return Err(JobError::Short);
        }
        let u = |i: usize| u32::from_le_bytes(buf[i * 4..i * 4 + 4].try_into().unwrap());
        if u(0) != JOB_MAGIC {
            return Err(JobError::Magic(u(0)));
        }
        let h = Self {
            dpi_x: u(1),
            dpi_y: u(2),
            row_bytes: u(3),
            rows: u(4),
            width_px: u(5),
            width_m: f32::from_bits(u(6)),
            channels: u(7),
            bits: u(8),
            passes: u(9),
            vsd: u(10),
        };
        if !matches!(h.bits, 1 | 2 | 4 | 8) {
            return Err(JobError::Bits(h.bits));
        }
        Ok(h)
    }

    pub fn data_len(&self) -> u64 {
        self.channels as u64 * self.rows as u64 * self.row_bytes as u64
    }

    pub fn encode(&self) -> [u8; JOB_HEADER_LEN] {
        let mut b = [0u8; JOB_HEADER_LEN];
        let vals = [
            JOB_MAGIC,
            self.dpi_x,
            self.dpi_y,
            self.row_bytes,
            self.rows,
            self.width_px,
            self.width_m.to_bits(),
            self.channels,
            self.bits,
            self.passes,
            self.vsd,
        ];
        for (i, v) in vals.iter().enumerate() {
            b[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        b
    }

    /// Row stride rule seen in capture 001: ceil(px × bits / 8) rounded up to 4.
    pub fn row_bytes_for(width_px: u32, bits: u32) -> u32 {
        (width_px * bits).div_ceil(8).div_ceil(4) * 4
    }
}

/// A parsed job borrowing its data.
pub struct Job<'a> {
    pub header: JobHeader,
    pub data: &'a [u8],
}

impl<'a> Job<'a> {
    pub fn parse(buf: &'a [u8]) -> Result<Self, JobError> {
        let header = JobHeader::parse(buf)?;
        let data = &buf[JOB_HEADER_LEN..];
        if data.len() as u64 != header.data_len() {
            return Err(JobError::Size {
                expected: header.data_len(),
                actual: data.len() as u64,
            });
        }
        Ok(Self { header, data })
    }

    /// Bytes of one row of one channel (row-interleaved layout, capture 001).
    pub fn row(&self, channel: u32, row: u32) -> &'a [u8] {
        let rb = self.header.row_bytes as usize;
        let start = (row as usize * self.header.channels as usize + channel as usize) * rb;
        &self.data[start..start + rb]
    }
}

/// Printer-specific white registration: the white layer lands this many
/// 1/1440-in rows too low relative to the colors on this M1630 (also with
/// the vendor driver), so jobs move the white channel UP by this much.
/// Calibrated 2026-12-18 with `opendtf print-weave --pattern white-offset`
/// (coarse strip: patch 3 = 12 rows; fine 6..18-row strip: patch 4 = 12 rows
/// ≈ 0.21 mm is cleanest, confirmed by eye).
pub const DEFAULT_WHITE_SHIFT_ROWS: u32 = 12;

/// Move channel `ch` of a row-interleaved job up by `rows` rows in place
/// (row y takes the content of row y + rows; the bottom rows become empty).
pub fn shift_channel_up(header: &JobHeader, data: &mut [u8], ch: u32, rows: u32) {
    if rows == 0 || ch >= header.channels {
        return;
    }
    let rb = header.row_bytes as usize;
    let at = |y: u32| (y as usize * header.channels as usize + ch as usize) * rb;
    for y in 0..header.rows {
        let src = y + rows;
        if src < header.rows {
            let (d, s) = (at(y), at(src));
            data.copy_within(s..s + rb, d);
        } else {
            let d = at(y);
            data[d..d + rb].fill(0);
        }
    }
}

/// Pixel `x` of a packed row, MSB-first.
pub fn pixel(row: &[u8], x: u32, bits: u32) -> u8 {
    let bit = x as usize * bits as usize;
    let byte = row[bit / 8];
    let shift = 8 - bits as usize - bit % 8;
    (byte >> shift) & ((1u16 << bits) - 1) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capture_001_header() -> JobHeader {
        JobHeader {
            dpi_x: 720,
            dpi_y: 1440,
            row_bytes: 1804,
            rows: 14401,
            width_px: 7201,
            width_m: f32::from_bits(0x3E82_10E9),
            channels: 5,
            bits: 2,
            passes: 8,
            vsd: 2,
        }
    }

    #[test]
    fn decodes_capture_001_header_bytes() {
        // First 48 bytes of capture 001, as reported from the capture rig.
        let hex = "55550000d0020000a00500000c070000413800002\
                   11c0000e910823e05000000020000000800000002000000\
                   0000000000000000";
        let hex: String = hex.split_whitespace().collect();
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        let h = JobHeader::parse(&bytes).unwrap();
        assert_eq!(h, capture_001_header());
        assert_eq!(
            h.data_len() + JOB_HEADER_LEN as u64,
            129_897_068,
            "matches capture 001 file size"
        );
        assert!((h.width_m - 0.254_035).abs() < 1e-5);
    }

    #[test]
    fn header_round_trips_and_stride_rule_holds() {
        let h = capture_001_header();
        assert_eq!(JobHeader::parse(&h.encode()).unwrap(), h);
        assert_eq!(JobHeader::row_bytes_for(7201, 2), 1804);
    }

    #[test]
    fn unpacks_2bpp_msb_first() {
        let row = [0b1101_0010u8];
        assert_eq!([0, 1, 2, 3].map(|x| pixel(&row, x, 2)), [3, 1, 0, 2]);
    }
}
