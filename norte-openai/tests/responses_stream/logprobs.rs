use super::shared::*;
use norte_core::{LogprobValue, StreamEvent};

#[tokio::test]
async fn a_text_delta_carries_the_logprobs_of_its_index() {
    let events = drain_partial(&[
        r#"{"type":"response.output_text.delta","output_index":2,"content_index":0,"delta":"Hi","logprobs":[{"token":"Hi","logprob":-0.1,"top_logprobs":[{"token":"Hello","logprob":-2.0}]}]}"#,
    ])
    .await.expect("events");

    let text = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::TextDelta { index, text } => Some((*index, text.as_str())),
            _ => None,
        })
        .expect("text delta");
    assert_eq!(text, (2, "Hi"));

    let entries = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::Logprobs { index, entries } if *index == 2 => Some(entries),
            _ => None,
        })
        .expect("logprobs");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].token, "Hi");
    assert_eq!(entries[0].logprob, LogprobValue::new(-0.1));
    assert_eq!(
        entries[0].bytes, None,
        "this wire carries no bytes for the token"
    );
    assert_eq!(entries[0].alternatives[0].token, "Hello");
    assert_eq!(entries[0].alternatives[0].logprob, LogprobValue::new(-2.0));
}

#[tokio::test]
async fn a_text_delta_without_logprobs_yields_text_alone() {
    let events = drain_partial(&[
        r#"{"type":"response.output_text.delta","output_index":0,"content_index":0,"delta":"plain"}"#,
    ])
    .await.expect("events");
    assert_eq!(events.len(), 1, "no probability event is invented");
    assert!(matches!(events[0], StreamEvent::TextDelta { .. }));
}
