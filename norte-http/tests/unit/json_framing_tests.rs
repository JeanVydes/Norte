//! Decoding a stream that is not `SSE`.
//!
//! `NDJSON` and a bare `JSON` sequence carry the same documents without the
//! `data:` prefix and the blank-line framing, so what differs is only where a
//! document ends: a line, or a value that closed.

use super::*;
use crate::StreamFraming;

fn data(events: Vec<Result<SseEvent>>) -> Vec<String> {
    events
        .into_iter()
        .map(|event| event.expect("decoded").data)
        .collect()
}

#[test]
fn ndjson_yields_one_event_per_line() {
    let mut decoder = JsonDecoder::new();
    let events = decoder.push(b"{\"a\":1}\n{\"b\":2}\n", StreamFraming::Ndjson);
    assert_eq!(data(events), vec!["{\"a\":1}", "{\"b\":2}"]);
    assert!(decoder.is_empty());
}

#[test]
fn ndjson_keeps_a_partial_line_for_the_next_chunk() {
    let mut decoder = JsonDecoder::new();
    assert!(decoder.push(b"{\"a\":", StreamFraming::Ndjson).is_empty());
    let events = decoder.push(b"1}\n", StreamFraming::Ndjson);
    assert_eq!(data(events), vec!["{\"a\":1}"]);
}

#[test]
fn a_json_sequence_yields_each_complete_value() {
    let mut decoder = JsonDecoder::new();
    let events = decoder.push(b"{\"a\":1}{\"b\":[2,3]}", StreamFraming::JsonSequence);
    assert_eq!(data(events), vec!["{\"a\":1}", "{\"b\":[2,3]}"]);
}

#[test]
fn a_json_sequence_waits_for_the_value_to_close() {
    let mut decoder = JsonDecoder::new();
    assert!(
        decoder
            .push(b"{\"a\":", StreamFraming::JsonSequence)
            .is_empty()
    );
    let events = decoder.push(b"1}", StreamFraming::JsonSequence);
    assert_eq!(data(events), vec!["{\"a\":1}"]);
}

#[test]
fn a_brace_inside_a_string_does_not_end_the_value() {
    let mut decoder = JsonDecoder::new();
    let events = decoder.push(br#"{"a":"}"}"#, StreamFraming::JsonSequence);
    assert_eq!(data(events), vec![r#"{"a":"}"}"#]);
}
