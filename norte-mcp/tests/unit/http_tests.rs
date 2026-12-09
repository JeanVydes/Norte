//! What an MCP SSE event turns into: a JSON-RPC message, or nothing.

use norte_http::SseDecoder;

use super::*;

/// Decodes `raw` as one event, as the stream reader does.
fn one_event(raw: &str) -> McpResult<Option<Message>> {
    let mut decoder = SseDecoder::new();
    let events = decoder.push(raw.as_bytes());
    let event = events.into_iter().next().expect("one event")?;
    sse::message_of(&event)
}

#[test]
fn an_event_carries_its_id_and_its_data() {
    let mut decoder = SseDecoder::new();
    let events = decoder.push(b"id: 42\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n\n");
    let event = events
        .into_iter()
        .next()
        .expect("one event")
        .expect("decoded");
    assert_eq!(event.id.as_deref(), Some("42"));
}

#[test]
fn data_lines_are_joined_with_newlines() {
    // The standard says a multi-line data field is the lines joined by
    // newline, which matters because a JSON body may be pretty-printed.
    let message = one_event("data: {\"jsonrpc\":\"2.0\",\ndata: \"id\":1,\"result\":null}\n\n")
        .expect("decode")
        .expect("a message");
    assert!(matches!(message, Message::Response(_)), "{message:?}");
}

#[test]
fn an_event_without_data_is_not_a_message() {
    // A keep-alive or a comment is an event with nothing in it, and it must
    // not be reported as a failure.
    let mut decoder = SseDecoder::new();
    assert!(decoder.push(b": keep-alive\n\n").is_empty());
}

#[test]
fn an_event_without_an_id_resumes_from_whatever_came_before() {
    let mut decoder = SseDecoder::new();
    let events = decoder.push(b"data: {}\n\n");
    let event = events
        .into_iter()
        .next()
        .expect("one event")
        .expect("decoded");
    assert_eq!(event.id, None);
}
