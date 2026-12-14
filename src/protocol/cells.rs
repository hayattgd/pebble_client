//! Codec for the `block_snapshot_cells` `cells` payload.
//!
//! `cells` is standard base64 of a **packed record stream**, one little-endian
//! 7-byte record per edited cell — no header, no framing, no compression:
//!
//! ```text
//! offset size  field
//!      0     2  x      u16 LE
//!      2     2  z      u16 LE
//!      4     1  y      u8          (vertical axis, grows upward)
//!      5     2  state  u16 LE      (block state, see blocks::from_pebble_state)
//! ```
//!
//! JSON `position` arrays are `[x, y, z]`, so a record is stored as `(x, z, y)`.
//! The stream is an *edit overlay*: only cells that differ from the terrain
//! generated from `(seed, terrain)` are present, sorted by `x` then `z` then
//! `y` in the captured sample.
//!
//! This layout was derived from `logs/join.log` (build 2026121207) and is
//! verified against the live server by the `cells` round-trip test in
//! `main.rs`. Note the community docs (`pebble-re/docs/WORLD.md` §5) call this
//! a "6-varint LEB128 stream"; that reading only works while every coordinate
//! byte is `< 0x80` and mis-parses samples such as `31 00 ac 00 …`.

/// Number of bytes per cell record.
pub const RECORD_SIZE: usize = 7;

/// One edited cell of the realm overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub x: u16,
    pub z: u16,
    pub y: u8,
    pub state: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CellsError {
    /// Payload length is not a multiple of [`RECORD_SIZE`].
    NotRecordAligned { len: usize },
}

impl std::fmt::Display for CellsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotRecordAligned { len } => write!(
                f,
                "cells payload of {len} bytes is not a multiple of {RECORD_SIZE}"
            ),
        }
    }
}

impl std::error::Error for CellsError {}

/// Decode a `cells` payload into its records.
pub fn decode(bytes: &[u8]) -> Result<Vec<Cell>, CellsError> {
    if bytes.len() % RECORD_SIZE != 0 {
        return Err(CellsError::NotRecordAligned {
            len: bytes.len(),
        });
    }

    Ok(bytes
        .chunks_exact(RECORD_SIZE)
        .map(|record| Cell {
            x: u16::from_le_bytes([record[0], record[1]]),
            z: u16::from_le_bytes([record[2], record[3]]),
            y: record[4],
            state: u16::from_le_bytes([record[5], record[6]]),
        })
        .collect())
}

/// Encode records back into a `cells` payload (round-trip inverse of [`decode`]).
pub fn encode(cells: &[Cell]) -> Vec<u8> {
    let mut out = Vec::with_capacity(cells.len() * RECORD_SIZE);
    for cell in cells {
        out.extend_from_slice(&cell.x.to_le_bytes());
        out.extend_from_slice(&cell.z.to_le_bytes());
        out.push(cell.y);
        out.extend_from_slice(&cell.state.to_le_bytes());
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
    const ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    let mut lookup = [0xFFu8; 256];
    for (index, byte) in ALPHABET.iter().enumerate() {
        lookup[*byte as usize] = index as u8;
    }

    if input.len() % 4 != 0 {
        return Err(format!("base64 length {} is not a multiple of 4", input.len()));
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
            state: 3202
        }));
        assert!(cells.contains(&Cell {
            x: 62,
            z: 158,
            y: 68,
            state: 3218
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
    fn rejects_misaligned_payload() {
        let err = decode(&CAPTURED[..111]).unwrap_err();
        assert_eq!(
            err,
            CellsError::NotRecordAligned { len: 111 }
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
