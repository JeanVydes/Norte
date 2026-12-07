use super::*;

#[test]
fn an_event_carries_its_id_and_its_data() {
    let mut event = SseEvent::default();
    let id = event.parse("id: 42\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}");
    assert_eq!(id.as_deref(), Some("42"));
    let message = event.into_message().expect("decode").expect("a message");
    assert!(matches!(message, Message::Response(_)), "{message:?}");
}

#[test]
fn data_lines_are_joined_with_newlines() {
    // The standard says a multi-line data field is the lines joined by
    // newline, which matters because a JSON body may be pretty-printed.
    let mut event = SseEvent::default();
    event.parse("data: {\"jsonrpc\":\"2.0\",\ndata: \"id\":1,\"result\":null}");
    let message = event.into_message().expect("decode").expect("a message");
    assert!(matches!(message, Message::Response(_)), "{message:?}");
}

#[test]
fn an_event_without_data_is_not_a_message() {
    // A keep-alive or a comment is an event with nothing in it, and it must
    // not be reported as a failure.
    let mut event = SseEvent::default();
    event.parse(": keep-alive");
    assert!(event.into_message().expect("decode").is_none());
}

#[test]
fn an_event_without_an_id_resumes_from_whatever_came_before() {
    let mut event = SseEvent::default();
    assert_eq!(event.parse("data: {}"), None);
}
