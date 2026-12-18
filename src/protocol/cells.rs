//! Codec for the `block_snapshot_cells` `cells` payload.
//!
//! `cells` is standard base64 of a **packed record stream**, one little-endian
//! 7-byte record per edited cell — no header, no framing, no compression:
//!
//! ```text
//! offset size  field
//!      0     2  x      u16 LE
//!      2     2  z      u16 LE
//!      4     1  y      u8          (vertical axis, grows upward; bit 7 = extended)
//!      5     2  state  u16 LE      (block state, see blocks::from_pebble_state)
//! ```
//!
//! Extended records (used by official Hall/dimension snapshots) set bit 7 of
//! the `y` byte, clear it to recover `y`, and append a 2-byte little-endian
//! extension after `state` (observed values `0xffde` / `0xffdf`), making the
//! record 9 bytes. See `pebble-re/PROTOCOL.md` and `pebble-re/client/protocol.py`.
//!
//! JSON `position` arrays are `[x, y, z]`, so a record is stored as `(x, z, y)`.
//! The stream is an *edit overlay*: only cells that differ from the terrain
//! generated from `(seed, terrain)` are present, sorted by `x` then `z` then
//! `y` in the captured sample.
//!
//! The ordinary layout was derived from `logs/join.log` (build 2026121207) and
//! is verified against the live server by the `cells` round-trip test in
//! `main.rs`. Note the older community docs called this a "6-varint LEB128
//! stream"; that reading only works while every coordinate byte is `< 0x80`
//! and mis-parses samples such as `31 00 ac 00 …`.

/// Number of bytes in an ordinary cell record.
pub const RECORD_SIZE: usize = 7;
/// Bit 7 of the `y` byte marks an extended record (plus a 2-byte extension).
pub const EXTENDED_FLAG: u8 = 0x80;
/// Number of bytes in the extension appended to an extended record.
pub const EXTENSION_SIZE: usize = 2;

/// One edited cell of the realm overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub x: u16,
    pub z: u16,
    pub y: u8,
    pub state: u16,
    /// The 2-byte extension of an extended record (`None` for ordinary 7-byte
    /// records).
    pub extra: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CellsError {
    /// Fewer than [`RECORD_SIZE`] bytes remained at `offset`.
    Truncated { offset: usize, remaining: usize },
    /// An extended record was missing its [`EXTENSION_SIZE`]-byte extension.
    TruncatedExtension { offset: usize },
}

impl std::fmt::Display for CellsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Truncated { offset, remaining } => write!(
                f,
                "cells payload truncated at offset {offset}: {remaining} byte(s) of {RECORD_SIZE} left"
            ),
            Self::TruncatedExtension { offset } => write!(
                f,
                "extended cell at offset {offset} is missing its {EXTENSION_SIZE}-byte extension"
            ),
        }
    }
}

impl std::error::Error for CellsError {}

/// Decode a `cells` payload into its records.
pub fn decode(bytes: &[u8]) -> Result<Vec<Cell>, CellsError> {
    let mut cells = Vec::new();
    let mut offset = 0;
    while offset < bytes.len() {
        if bytes.len() - offset < RECORD_SIZE {
            return Err(CellsError::Truncated {
                offset,
                remaining: bytes.len() - offset,
            });
        }
        let record = &bytes[offset..offset + RECORD_SIZE];
        let x = u16::from_le_bytes([record[0], record[1]]);
        let z = u16::from_le_bytes([record[2], record[3]]);
        let y_raw = record[4];
        let state = u16::from_le_bytes([record[5], record[6]]);
        offset += RECORD_SIZE;

        let (y, extra) = if y_raw & EXTENDED_FLAG != 0 {
            if bytes.len() - offset < EXTENSION_SIZE {
                return Err(CellsError::TruncatedExtension {
                    offset: offset - RECORD_SIZE,
                });
            }
            let extra = u16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
            offset += EXTENSION_SIZE;
            (y_raw & !EXTENDED_FLAG, Some(extra))
        } else {
            (y_raw, None)
        };

        cells.push(Cell {
            x,
            z,
            y,
            state,
            extra,
        });
    }
    Ok(cells)
}

/// Encode records back into a `cells` payload (round-trip inverse of [`decode`]).
pub fn encode(cells: &[Cell]) -> Vec<u8> {
    let mut out = Vec::with_capacity(cells.len() * RECORD_SIZE);
    for cell in cells {
        out.extend_from_slice(&cell.x.to_le_bytes());
        out.extend_from_slice(&cell.z.to_le_bytes());
        match cell.extra {
            Some(extra) => {
                out.push(cell.y | EXTENDED_FLAG);
                out.extend_from_slice(&cell.state.to_le_bytes());
                out.extend_from_slice(&extra.to_le_bytes());
            }
            None => {
                out.push(cell.y);
                out.extend_from_slice(&cell.state.to_le_bytes());
            }
        }
    }
    out
}

/// Decode a standard-base64 `cells` string from a `block_snapshot_cells` frame.
///
/// The wire payload is base64, but the frame itself is JSON, so callers decode
/// the string first; this helper keeps that step in one place.
pub fn decode_base64(payload: &str) -> Result<Vec<Cell>, String> {
    let bytes = base64_decode(payload)?;
    decode(&bytes).map_err(|err| err.to_string())
}

/// Minimal standard-base64 decoder (padding required, no whitespace).
///
/// Kept dependency-free because the crate only needs this one decode step.
pub fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    let mut lookup = [0xFFu8; 256];
    for (index, byte) in ALPHABET.iter().enumerate() {
        lookup[*byte as usize] = index as u8;
    }

    if input.len() % 4 != 0 {
        return Err(format!(
            "base64 length {} is not a multiple of 4",
            input.len()
        ));
    }

    let mut out = Vec::with_capacity(input.len() / 4 * 3);
    let bytes = input.as_bytes();

    for chunk in bytes.chunks_exact(4) {
        let last = chunk[3] == b'=';

        let mut value = 0u32;
        let mut bits = 0;
        for (index, byte) in chunk.iter().enumerate() {
            if *byte == b'=' {
                if index < 2 {
                    return Err("'=' in an unexpected position".into());
                }
                if index == 2 && !last {
                    return Err("'=' in an unexpected position".into());
                }
                continue;
            }
            let digit = lookup[*byte as usize];
            if digit == 0xFF {
                return Err(format!("invalid base64 byte {:?}", *byte as char));
            }
            value = (value << 6) | digit as u32;
            bits += 6;
        }

        while bits >= 8 {
            bits -= 8;
            out.push((value >> bits) as u8);
        }
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `cells` from `logs/join.log` (`block_snapshot_cells`, revision 29,
    /// build 2026121207), base64-decoded to raw bytes.
    const CAPTURED: [u8; 112] = [
        0x31, 0x00, 0xac, 0x00, 0x41, 0x82, 0x0c, 0x31, 0x00, 0xac, 0x00, 0x42, 0x92, 0x0c, 0x3e,
        0x00, 0x9e, 0x00, 0x43, 0x82, 0x0c, 0x3e, 0x00, 0x9e, 0x00, 0x44, 0x92, 0x0c, 0x48, 0x00,
        0xa6, 0x00, 0x44, 0x82, 0x0c, 0x48, 0x00, 0xa6, 0x00, 0x45, 0x92, 0x0c, 0x52, 0x00, 0xae,
        0x00, 0x41, 0x87, 0x0c, 0x52, 0x00, 0xae, 0x00, 0x42, 0x97, 0x0c, 0x55, 0x00, 0x2f, 0x00,
        0x40, 0x00, 0x00, 0x55, 0x00, 0x30, 0x00, 0x40, 0x00, 0x00, 0x55, 0x00, 0x31, 0x00, 0x40,
        0x00, 0x00, 0x56, 0x00, 0x2e, 0x00, 0x41, 0x40, 0x01, 0x56, 0x00, 0x2f, 0x00, 0x41, 0x40,
        0x01, 0x57, 0x00, 0x2e, 0x00, 0x41, 0x40, 0x01, 0x13, 0x01, 0x6b, 0x01, 0x55, 0x82, 0x0c,
        0x13, 0x01, 0x6b, 0x01, 0x56, 0x92, 0x0c,
    ];

    #[test]
    fn decodes_captured_snapshot() {
        let cells = decode(&CAPTURED).unwrap();

        assert_eq!(cells.len(), 16);

        // The edit `{"position":[62,67,158]}` from the same capture proves the
        // field order: JSON `[x, y, z]` maps to record `(x, z, y)`.
        assert!(cells.contains(&Cell {
            x: 62,
            z: 158,
            y: 67,
            state: 3202,
            extra: None,
        }));
        assert!(cells.contains(&Cell {
            x: 62,
            z: 158,
            y: 68,
            state: 3218,
            extra: None,
        }));

        // Column pairs are dirt (material 200) under grass (material 201).
        for cell in &cells {
            if cell.state != 0 {
                assert!(cell.state >> 4 <= 511, "implausible material in {cell:?}");
            }
        }
    }

    #[test]
    fn encode_round_trips() {
        let cells = decode(&CAPTURED).unwrap();
        assert_eq!(encode(&cells), CAPTURED);
    }

    #[test]
    fn rejects_truncated_payload() {
        assert_eq!(
            decode(&CAPTURED[..111]).unwrap_err(),
            CellsError::Truncated {
                offset: 105,
                remaining: 6,
            }
        );
        assert_eq!(
            decode(b"\x00").unwrap_err(),
            CellsError::Truncated {
                offset: 0,
                remaining: 1,
            }
        );
    }

    #[test]
    fn decodes_extended_hall_cell() {
        // Official Hall extended record from the pebble-re docs/test client:
        // x=86, z=63, y=64|0x80, state=6144, extra=0xffdf.
        let raw = [0x56, 0x00, 0x3f, 0x00, 0xc0, 0x00, 0x18, 0xdf, 0xff];
        let expected = Cell {
            x: 86,
            z: 63,
            y: 64,
            state: 6144,
            extra: Some(0xffdf),
        };
        assert_eq!(decode(&raw).unwrap(), vec![expected]);
        assert_eq!(encode(&[expected]), raw);
    }

    #[test]
    fn decodes_mixed_ordinary_and_extended_stream() {
        let mut mixed = Vec::new();
        mixed.extend_from_slice(&[16, 0, 55, 0, 64, 0x40, 0x1a]); // x16,z55,y64,state6720
        mixed.extend_from_slice(&[0x56, 0x00, 0x3f, 0x00, 0xc0, 0x00, 0x18, 0xdf, 0xff]);
        mixed.extend_from_slice(&[16, 0, 56, 0, 64, 0x90, 0x3d]); // x16,z56,y64,state15760

        let cells = decode(&mixed).unwrap();
        assert_eq!(cells.len(), 3);
        assert_eq!(
            (
                cells[0].x,
                cells[0].y,
                cells[0].z,
                cells[0].state,
                cells[0].extra
            ),
            (16, 64, 55, 6720, None)
        );
        assert_eq!(
            (
                cells[1].x,
                cells[1].y,
                cells[1].z,
                cells[1].state,
                cells[1].extra
            ),
            (86, 64, 63, 6144, Some(0xffdf))
        );
        assert_eq!(
            (
                cells[2].x,
                cells[2].y,
                cells[2].z,
                cells[2].state,
                cells[2].extra
            ),
            (16, 64, 56, 15760, None)
        );
        assert_eq!(encode(&cells), mixed);

        // A truncated extension is rejected cleanly.
        assert_eq!(
            decode(&[0x56, 0x00, 0x3f, 0x00, 0xc0, 0x00, 0x18, 0xdf]).unwrap_err(),
            CellsError::TruncatedExtension { offset: 0 }
        );
    }

    #[test]
    fn base64_matches_known_vector() {
        // RFC 4648 vectors: "Man" -> "TWFu", "Ma" -> "TWE=" (one '=' pad).
        assert_eq!(base64_decode("TWFu").unwrap(), b"Man");
        assert_eq!(base64_decode("TWE=").unwrap(), b"Ma");
        assert_eq!(base64_decode("SGVsbG8=").unwrap(), b"Hello");
        assert!(base64_decode("abc").is_err());
    }

    #[test]
    fn base64_decodes_captured_payload() {
        // The verbatim `cells` string from `logs/join.log`.
        let wire = "MQCsAEGCDDEArABCkgw+AJ4AQ4IMPgCeAESSDEgApgBEggxIAKYARZIMUgCuAEGHDFIA\
                    rgBClwxVAC8AQAAAVQAwAEAAAFUAMQBAAABWAC4AQUABVgAvAEFAAVcALgBBQAETA\
                    WsBVYIMEwFrAVaSDA==";

        assert_eq!(base64_decode(wire).unwrap(), CAPTURED);
    }
}
