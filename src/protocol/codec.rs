use serde::Serialize;
use serde::de::DeserializeOwned;
use std::io;

const HEADER_SIZE: usize = 4;
pub const MAX_PACKET_SIZE: usize = 0x4000;

#[derive(Debug)]
pub enum CodecError {
    Io(io::Error),
    Json(serde_json::Error),
    PacketTooLarge(usize),
}

impl From<io::Error> for CodecError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<serde_json::Error> for CodecError {
    fn from(err: serde_json::Error) -> Self {
        Self::Json(err)
    }
}

pub struct PacketCodec {
    buffer: Vec<u8>,
}

impl PacketCodec {
    pub fn new() -> Self {
        Self { buffer: Vec::new() }
    }

    /// Append received TCP bytes to the internal buffer.
    pub fn feed(&mut self, data: &[u8]) {
        self.buffer.extend_from_slice(data);
    }

    /// Extract the next complete JSON packet.
    ///
    /// Returns `Ok(None)` if the buffer doesn't contain a complete packet.
    pub fn decode<T: DeserializeOwned>(&mut self) -> Result<Option<T>, CodecError> {
        if self.buffer.len() < HEADER_SIZE {
            return Ok(None);
        }

        let length = u32::from_be_bytes(self.buffer[..HEADER_SIZE].try_into().unwrap()) as usize;

        if length > MAX_PACKET_SIZE {
            return Err(CodecError::PacketTooLarge(length));
        }

        let frame_length = HEADER_SIZE + length;

        if self.buffer.len() < frame_length {
            return Ok(None);
        }

        let payload = self.buffer[HEADER_SIZE..frame_length].to_vec();
        self.buffer.drain(..frame_length);

        let packet = serde_json::from_slice(&payload)?;

        Ok(Some(packet))
    }

    /// Encode a packet into Pebble's wire format.
    pub fn encode<T: Serialize>(packet: &T) -> Result<Vec<u8>, CodecError> {
        let payload = serde_json::to_vec(packet)?;

        if payload.len() > MAX_PACKET_SIZE {
            return Err(CodecError::PacketTooLarge(payload.len()));
        }

        let length = u32::try_from(payload.len()).expect("packet size was checked");

        let mut buffer = Vec::with_capacity(HEADER_SIZE + payload.len());

        buffer.extend_from_slice(&length.to_be_bytes());
        buffer.extend_from_slice(&payload);

        Ok(buffer)
    }
}

impl Default for PacketCodec {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn encode_packet() {
        let packet = json!({
            "type": "ping"
        });

        let encoded = PacketCodec::encode(&packet).unwrap();

        let expected_payload = br#"{"type":"ping"}"#;

        assert_eq!(
            &encoded[..4],
            &(expected_payload.len() as u32).to_be_bytes()
        );

        assert_eq!(&encoded[4..], expected_payload);
    }

    #[test]
    fn decode_packet() {
        let payload = br#"{"type":"ping"}"#;

        let mut data = Vec::new();
        data.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        data.extend_from_slice(payload);

        let mut codec = PacketCodec::new();
        codec.feed(&data);

        let packet: Value = codec.decode().unwrap().unwrap();

        assert_eq!(
            packet,
            json!({
                "type": "ping"
            })
        );
    }

    #[test]
    fn incomplete_header() {
        let mut codec = PacketCodec::new();

        codec.feed(&[0x00, 0x00]);

        let result: Option<Value> = codec.decode().unwrap();

        assert!(result.is_none());
    }

    #[test]
    fn incomplete_payload() {
        let mut codec = PacketCodec::new();

        codec.feed(&[0x00, 0x00, 0x00, 0x05, b'{', b'}']);

        let result: Option<Value> = codec.decode().unwrap();

        assert!(result.is_none());
    }

    #[test]
    fn fragmented_packet() {
        let payload = br#"{"type":"ping"}"#;

        let mut data = Vec::new();
        data.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        data.extend_from_slice(payload);

        let mut codec = PacketCodec::new();

        // First fragment
        codec.feed(&data[..3]);
        assert!(codec.decode::<Value>().unwrap().is_none());

        // Second fragment
        codec.feed(&data[3..8]);
        assert!(codec.decode::<Value>().unwrap().is_none());

        // Final fragment
        codec.feed(&data[8..]);

        let packet: Value = codec.decode().unwrap().unwrap();

        assert_eq!(packet["type"], "ping");
    }

    #[test]
    fn multiple_packets() {
        let first = PacketCodec::encode(&json!({"type": "ping"})).unwrap();
        let second = PacketCodec::encode(&json!({"type": "pong"})).unwrap();

        let mut data = first;
        data.extend_from_slice(&second);

        let mut codec = PacketCodec::new();
        codec.feed(&data);

        let first: Value = codec.decode().unwrap().unwrap();
        let second: Value = codec.decode().unwrap().unwrap();

        assert_eq!(first["type"], "ping");
        assert_eq!(second["type"], "pong");

        assert!(codec.decode::<Value>().unwrap().is_none());
    }

    #[test]
    fn oversized_packet() {
        let mut codec = PacketCodec::new();

        let length = (MAX_PACKET_SIZE + 1) as u32;
        codec.feed(&length.to_be_bytes());

        let result = codec.decode::<Value>();

        assert!(matches!(result, Err(CodecError::PacketTooLarge(_))));
    }

    #[test]
    fn invalid_json() {
        let payload = b"not json";

        let mut data = Vec::new();
        data.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        data.extend_from_slice(payload);

        let mut codec = PacketCodec::new();
        codec.feed(&data);

        assert!(matches!(codec.decode::<Value>(), Err(CodecError::Json(_))));
    }
}
