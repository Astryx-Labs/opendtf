//! Register-level board operations (see docs/protocol/vendor-data-notes.md §1).
//!
//! The board is driven through a flat byte-addressed register space
//! (main board 0x40xx, head board 0x41xx/0x42xx). How one op is framed on
//! USB is still unknown, so this module only models and parses the ops.

/// The printer's flash memory: the 0x40D0–0x40DF command block and the
/// 0x5000–0x5FFF window, where the printer keeps its own settings and
/// counters. OpenDTF never writes either.
pub fn is_flash(a: u16) -> bool {
    (0x40D0..=0x40DF).contains(&a) || (0x5000..=0x5FFF).contains(&a)
}

/// One register operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegOp {
    /// `reg[addr] = value`
    Write { addr: u16, value: u8 },
    /// `reg[addr] |= mask`
    Or { addr: u16, mask: u8 },
    /// `reg[addr] &= mask`
    And { addr: u16, mask: u8 },
    /// Poll until `reg[addr] & mask != 0`.
    WaitAny { addr: u16, mask: u8 },
    /// End-of-sequence marker.
    End,
}

/// A named register op as it appears in a vendor init script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptEntry {
    pub sequence: String,
    pub reg_name: String,
    pub op: RegOp,
}

#[derive(Debug, thiserror::Error)]
pub enum ScriptError {
    #[error("entry {0}: bad {1}")]
    Bad(usize, &'static str),
    #[error("entry {0}: unknown op {1:?}")]
    UnknownOp(usize, String),
}

/// Parse the `[CmdInfoN]` sections of a vendor board-init script (INI text,
/// already decoded to UTF-8). Unused entries (empty `OptType`) are skipped.
///
/// The script itself is never shipped with OpenDTF: the user points the tool
/// at the file from their own vendor installation.
pub fn parse_init_script(text: &str) -> Result<Vec<ScriptEntry>, ScriptError> {
    let mut sections: Vec<Vec<(String, String)>> = Vec::new();
    let mut in_cmd = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_cmd = line.starts_with("[CmdInfo");
            if in_cmd {
                sections.push(Vec::new());
            }
        } else if in_cmd && let Some((k, v)) = line.split_once('=') {
            sections
                .last_mut()
                .unwrap()
                .push((k.trim().to_owned(), v.trim().to_owned()));
        }
    }

    let mut out = Vec::new();
    for (i, kv) in sections.iter().enumerate() {
        let get = |k: &str| {
            kv.iter()
                .find(|(key, _)| key == k)
                .map(|(_, v)| v.as_str())
                .unwrap_or("")
        };
        let opt = get("OptType");
        if opt.is_empty() {
            continue;
        }
        let addr: u16 = get("Addr")
            .parse()
            .map_err(|_| ScriptError::Bad(i, "Addr"))?;
        let data: u8 = get("Data")
            .parse()
            .map_err(|_| ScriptError::Bad(i, "Data"))?;
        let op = match opt {
            "RegWrite" => RegOp::Write { addr, value: data },
            "WriteOR" => RegOp::Or { addr, mask: data },
            "WriteAnd" => RegOp::And { addr, mask: data },
            "ReadAnd" => RegOp::WaitAny { addr, mask: data },
            "InitEnd" => RegOp::End,
            other => return Err(ScriptError::UnknownOp(i, other.to_owned())),
        };
        out.push(ScriptEntry {
            sequence: get("KeyName").to_owned(),
            reg_name: get("RegName").to_owned(),
            op,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ops_and_skips_unused() {
        let text = "[TotalCmdNumbers]\nCmdNums=3\n\
            [CmdInfo0]\nKeyName=Init\nOptType=RegWrite\nRegName=LED[7:0]\nAddr=16407\nData=176\n\
            [CmdInfo1]\nKeyName=\nOptType=\nRegName=\nAddr=0\nData=0\n\
            [CmdInfo2]\nKeyName=Init\nOptType=ReadAnd\nRegName=ST[7:0]\nAddr=16399\nData=1\n";
        let ops = parse_init_script(text).unwrap();
        assert_eq!(ops.len(), 2);
        assert_eq!(
            ops[0].op,
            RegOp::Write {
                addr: 0x4017,
                value: 176
            }
        );
        assert_eq!(
            ops[1].op,
            RegOp::WaitAny {
                addr: 0x400F,
                mask: 1
            }
        );
        assert_eq!(ops[1].sequence, "Init");
    }

    #[test]
    fn rejects_unknown_op() {
        let text = "[CmdInfo0]\nOptType=Frobnicate\nAddr=1\nData=1\n";
        assert!(matches!(
            parse_init_script(text),
            Err(ScriptError::UnknownOp(0, _))
        ));
    }
}
