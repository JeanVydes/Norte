//! Header decoding of an event-stream frame.

use super::super::tests::encode_frame;
use super::*;

/// The offset the header block starts at: the prelude.
const HEADERS_START: usize = 12;

fn header_end(frame: &[u8]) -> usize {
    let length = frame
        .get(4..8)
        .and_then(|slice| <[u8; 4]>::try_from(slice).ok());
    let length = length.map_or(0, u32::from_be_bytes);
    HEADERS_START.saturating_add(usize::try_from(length).unwrap_or(0))
}

fn headers_of(frame: &[u8]) -> &[u8] {
    frame
        .get(HEADERS_START..header_end(frame))
        .unwrap_or_default()
}

#[test]
fn every_header_type_decodes() {
    let uuid = [7u8; 16];
    let frame = encode_frame(
        &[
            ("bool", HeaderValue::Bool(true)),
            ("off", HeaderValue::Bool(false)),
            ("byte", HeaderValue::Byte(-3)),
            ("short", HeaderValue::Int16(-300)),
            ("int", HeaderValue::Int32(-70_000)),
            ("long", HeaderValue::Int64(-5_000_000_000)),
            (
                "blob",
                HeaderValue::Bytes(bytes::Bytes::from_static(b"\x00\x01")),
            ),
            ("text", HeaderValue::String("hello".to_owned())),
            ("when", HeaderValue::Timestamp(1_700_000_000_000)),
            ("id", HeaderValue::Uuid(uuid)),
        ],
        b"payload",
    );
    let decoded = parse(headers_of(&frame), 128).expect("headers");
    let expected = [
        ("bool", HeaderValue::Bool(true)),
        ("off", HeaderValue::Bool(false)),
        ("byte", HeaderValue::Byte(-3)),
        ("short", HeaderValue::Int16(-300)),
        ("int", HeaderValue::Int32(-70_000)),
        ("long", HeaderValue::Int64(-5_000_000_000)),
        (
            "blob",
            HeaderValue::Bytes(bytes::Bytes::from_static(b"\x00\x01")),
        ),
        ("text", HeaderValue::String("hello".to_owned())),
        ("when", HeaderValue::Timestamp(1_700_000_000_000)),
        ("id", HeaderValue::Uuid(uuid)),
    ];
    assert_eq!(decoded.len(), expected.len());
    for (name, value) in expected {
        assert_eq!(decoded.get(name), Some(&value), "{name}");
    }
}

#[test]
fn a_header_name_twice_is_refused() {
    let frame = encode_frame(
        &[
            ("same", HeaderValue::String("a".to_owned())),
            ("same", HeaderValue::String("b".to_owned())),
        ],
        b"",
    );
    let error = parse(headers_of(&frame), 128).expect_err("duplicate");
    assert!(error.to_string().contains("twice"), "{error}");
}

#[test]
fn an_unknown_type_tag_is_refused() {
    // One header: a one-byte name, then a type tag no value uses.
    let error = parse(&[0, 1, b'a', 42], 128).expect_err("unknown tag");
    assert!(
        error.to_string().contains("unknown header type 42"),
        "{error}"
    );
}

#[test]
fn a_truncated_value_is_refused() {
    // A string header whose declared length is longer than what is there.
    let error = parse(&[0, 1, b'a', 7, 0, 9, b'x'], 128).expect_err("truncated");
    assert!(error.to_string().contains("truncated"), "{error}");
}

#[test]
fn more_headers_than_the_limit_is_refused() {
    let error = parse(&[0, 1, b'a', 0, 0, 1, b'b', 0], 1).expect_err("too many");
    assert!(error.to_string().contains("too many headers"), "{error}");
}
