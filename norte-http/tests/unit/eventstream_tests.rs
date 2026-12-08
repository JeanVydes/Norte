//! The event-stream decoder: splits, checksums, lengths and limits.
//!
//! The frames are written by `encode_frame`, which is the same code the
//! decoder's tests use for convenience; the values it checks (a `CRC32`, a
//! big-endian length) are the protocol's, and the corruption cases below flip
//! bytes of a valid frame rather than building an invalid one on purpose.

use super::*;
use crate::eventstream::HeaderValue;
#[path = "eventstream_frame.rs"]
mod frame;

pub(super) use frame::encode_frame;

fn frame(payload: &[u8]) -> Vec<u8> {
    encode_frame(
        &[(":message-type", HeaderValue::String("event".to_owned()))],
        payload,
    )
}

fn decode_all(bytes: &[u8]) -> Vec<Result<EventStreamMessage>> {
    let mut decoder = EventStreamDecoder::default();
    let mut out = decoder.push(bytes);
    out.extend(decoder.push(b""));
    out
}

#[test]
fn a_whole_frame_decodes() {
    let messages = decode_all(&frame(b"{\"a\":1}"));
    assert_eq!(messages.len(), 1);
    let message = messages[0].as_ref().expect("decoded");
    assert_eq!(message.header(":message-type"), Some("event"));
    assert_eq!(message.payload, Bytes::from_static(b"{\"a\":1}"));
}

#[test]
fn a_frame_split_byte_by_byte_decodes_once() {
    let bytes = frame(b"payload");
    let mut decoder = EventStreamDecoder::default();
    let mut done = Vec::new();
    for (position, byte) in bytes.iter().enumerate() {
        let batch = decoder.push(&[*byte]);
        if position + 1 < bytes.len() {
            assert!(batch.is_empty(), "a partial frame decodes nothing");
        } else {
            done.extend(batch);
        }
    }
    assert_eq!(done.len(), 1);
    assert!(done[0].is_ok());
    assert!(decoder.is_empty());
}

#[test]
fn several_frames_in_one_chunk_all_survive() {
    let mut bytes = frame(b"one");
    bytes.extend(frame(b"two"));
    bytes.extend(frame(b"three"));
    let messages = decode_all(&bytes);
    let payloads: Vec<&[u8]> = messages
        .iter()
        .filter_map(|message| message.as_ref().ok())
        .map(|message| message.payload.as_ref())
        .collect();
    assert_eq!(payloads, vec![b"one".as_slice(), b"two", b"three"]);
}

#[test]
fn a_bad_prelude_checksum_is_an_error() {
    let mut bytes = frame(b"payload");
    if let Some(byte) = bytes.get_mut(9) {
        *byte ^= 0xff;
    }
    let messages = decode_all(&bytes);
    let error = messages[0].as_ref().expect_err("checksum");
    assert!(error.to_string().contains("prelude"), "{error}");
}

#[test]
fn a_bad_message_checksum_is_an_error() {
    let mut bytes = frame(b"payload");
    let last = bytes.len().saturating_sub(1);
    if let Some(byte) = bytes.get_mut(last) {
        *byte ^= 0xff;
    }
    let messages = decode_all(&bytes);
    let error = messages[0].as_ref().expect_err("checksum");
    assert!(error.to_string().contains("message"), "{error}");
}

#[test]
fn a_declared_length_below_the_overhead_is_an_error() {
    let mut bytes = frame(b"payload");
    // A total length smaller than the fixed overhead, with a valid prelude CRC.
    let short: u32 = 8;
    bytes
        .get_mut(..4)
        .unwrap_or_default()
        .copy_from_slice(&short.to_be_bytes());
    let prelude_crc = {
        let mut hasher = crc32fast::Hasher::new();
        hasher.update(bytes.get(..8).unwrap_or_default());
        hasher.finalize()
    };
    bytes
        .get_mut(8..12)
        .unwrap_or_default()
        .copy_from_slice(&prelude_crc.to_be_bytes());
    let messages = decode_all(&bytes);
    let error = messages[0].as_ref().expect_err("length");
    assert!(error.to_string().contains("out of bounds"), "{error}");
}

#[test]
fn a_huge_declared_length_is_refused_by_the_local_limit() {
    let mut bytes = frame(b"payload");
    let huge: u32 = u32::MAX;
    bytes
        .get_mut(..4)
        .unwrap_or_default()
        .copy_from_slice(&huge.to_be_bytes());
    let prelude_crc = {
        let mut hasher = crc32fast::Hasher::new();
        hasher.update(bytes.get(..8).unwrap_or_default());
        hasher.finalize()
    };
    bytes
        .get_mut(8..12)
        .unwrap_or_default()
        .copy_from_slice(&prelude_crc.to_be_bytes());
    let messages = decode_all(&bytes);
    let error = messages[0].as_ref().expect_err("limit");
    assert!(error.to_string().contains("out of bounds"), "{error}");
}

#[test]
fn a_payload_over_the_limit_is_refused() {
    let limits = EventStreamLimits {
        max_payload_bytes: 2,
        ..EventStreamLimits::default()
    };
    let mut decoder = EventStreamDecoder::new(limits);
    let messages = decoder.push(&frame(b"too long"));
    let error = messages[0].as_ref().expect_err("payload limit");
    assert!(error.to_string().contains("payload"), "{error}");
}

#[test]
fn an_empty_payload_is_a_valid_frame() {
    let messages = decode_all(&frame(b""));
    assert_eq!(messages[0].as_ref().expect("decoded").payload, Bytes::new());
}

#[test]
fn eof_with_a_partial_frame_is_an_error() {
    let bytes = frame(b"payload");
    let cut = bytes.len().saturating_sub(3);
    let mut decoder = EventStreamDecoder::default();
    assert!(
        decoder
            .push(bytes.get(..cut).unwrap_or_default())
            .is_empty()
    );
    let error = decoder.finish().expect_err("partial frame at EOF");
    assert!(error.to_string().contains("inside a frame"), "{error}");
}

#[test]
fn eof_after_whole_frames_is_clean() {
    let mut decoder = EventStreamDecoder::default();
    assert_eq!(decoder.push(&frame(b"one")).len(), 1);
    assert!(decoder.finish().is_ok());
}

#[test]
fn a_failed_decoder_never_resumes() {
    let mut bytes = frame(b"one");
    let last = bytes.len().saturating_sub(1);
    if let Some(byte) = bytes.get_mut(last) {
        *byte ^= 0xff;
    }
    bytes.extend(frame(b"two"));
    let mut decoder = EventStreamDecoder::default();
    let failed = decoder.push(&bytes);
    assert!(failed[0].is_err());
    assert!(decoder.push(&frame(b"three")).is_empty());
    assert!(decoder.finish().is_err());
}
