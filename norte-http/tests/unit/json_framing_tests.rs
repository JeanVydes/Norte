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

#[test]
fn split_utf8_and_unterminated_ndjson_are_not_lost() {
    for framing in [StreamFraming::JsonSequence, StreamFraming::Ndjson] {
        let mut decoder = JsonDecoder::new();
        let mut events = Vec::new();
        for byte in r#"{"word":"café"}"#.as_bytes() {
            events.extend(decoder.push(std::slice::from_ref(byte), framing));
        }
        events.extend(decoder.finish().expect("valid EOF").map(Ok));
        assert_eq!(data(events), vec![r#"{"word":"café"}"#]);
    }
}

#[test]
fn incomplete_json_does_not_turn_into_empty_success_at_eof() {
    for framing in [StreamFraming::JsonSequence, StreamFraming::Ndjson] {
        let mut decoder = JsonDecoder::new();
        assert!(decoder.push(br#"{"unfinished":"#, framing).is_empty());
        assert!(decoder.finish().is_err());
    }
}

#[test]
fn split_number_keeps_its_fraction_and_exponent() {
    let mut decoder = JsonDecoder::new();
    let mut events = Vec::new();
    for chunk in ["1", ".2", "e-3", " true", "null", r#""end""#] {
        events.extend(decoder.push(chunk.as_bytes(), StreamFraming::JsonSequence));
    }
    assert_eq!(data(events), vec!["1.2e-3", "true", "null", r#""end""#]);
}
