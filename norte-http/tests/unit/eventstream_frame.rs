//! Writing a frame, for the decoder's tests.
//!
//! The values are the protocol's: a big-endian length, a header block, and two
//! CRC32s. What the decoder checks against them is the point; this only builds
//! input.

use bytes::{BufMut, BytesMut};

use crate::eventstream::{HeaderValue, OVERHEAD};

/// The `CRC32` (IEEE 802.3, the one zlib uses) of `bytes`.
fn crc32(bytes: &[u8]) -> u32 {
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(bytes);
    hasher.finalize()
}

/// Writes one frame: the framing is read by Norte and produced by AWS, so this
/// exists only to feed the decoder a valid one.
pub(crate) fn encode_frame(headers: &[(&str, HeaderValue)], payload: &[u8]) -> Vec<u8> {
    let mut header_bytes = BytesMut::new();
    for (name, value) in headers {
        header_bytes.put_u16(u16::try_from(name.len()).unwrap_or(u16::MAX));
        header_bytes.put_slice(name.as_bytes());
        match value {
            HeaderValue::Bool(true) => header_bytes.put_u8(0),
            HeaderValue::Bool(false) => header_bytes.put_u8(1),
            HeaderValue::Byte(number) => {
                header_bytes.put_u8(2);
                header_bytes.put_i8(*number);
            }
            HeaderValue::Int16(number) => {
                header_bytes.put_u8(3);
                header_bytes.put_i16(*number);
            }
            HeaderValue::Int32(number) => {
                header_bytes.put_u8(4);
                header_bytes.put_i32(*number);
            }
            HeaderValue::Int64(number) => {
                header_bytes.put_u8(5);
                header_bytes.put_i64(*number);
            }
            HeaderValue::Bytes(bytes) => {
                header_bytes.put_u8(6);
                header_bytes.put_u16(u16::try_from(bytes.len()).unwrap_or(u16::MAX));
                header_bytes.put_slice(bytes);
            }
            HeaderValue::String(text) => {
                header_bytes.put_u8(7);
                header_bytes.put_u16(u16::try_from(text.len()).unwrap_or(u16::MAX));
                header_bytes.put_slice(text.as_bytes());
            }
            HeaderValue::Timestamp(millis) => {
                header_bytes.put_u8(8);
                header_bytes.put_i64(*millis);
            }
            HeaderValue::Uuid(uuid) => {
                header_bytes.put_u8(9);
                header_bytes.put_slice(uuid);
            }
        }
    }
    let total = OVERHEAD
        .saturating_add(header_bytes.len())
        .saturating_add(payload.len());
    let mut frame = BytesMut::with_capacity(total);
    frame.extend_from_slice(&u32::try_from(total).unwrap_or(u32::MAX).to_be_bytes());
    frame.extend_from_slice(
        &u32::try_from(header_bytes.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    let prelude_crc = crc32(frame.get(..8).unwrap_or_default());
    frame.extend_from_slice(&prelude_crc.to_be_bytes());
    frame.extend_from_slice(&header_bytes);
    frame.extend_from_slice(payload);
    let message_crc = crc32(&frame);
    frame.extend_from_slice(&message_crc.to_be_bytes());
    frame.to_vec()
}
