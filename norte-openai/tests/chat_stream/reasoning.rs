//! Text, reasoning and usage.

use super::shared::*;
use norte_core::ContinuityAdapter;
use norte_core::{FinishReason, ReasoningVisibility, StreamEvent};

#[tokio::test]
async fn an_opaque_reasoning_block_is_replayed_in_the_next_request() {
    // The full trip: decode an encrypted reasoning block, accumulate it, and
    // build the next request from what the accumulator kept.
    let encrypted = r#"{"type":"reasoning.encrypted","data":"cipher","id":"rs_1","format":"openai-responses-v1","index":0}"#;
    let data = [
        format!(r#"{{"choices":[{{"index":0,"delta":{{"reasoning_details":[{encrypted}]}},"finish_reason":null}}]}}"#),
        r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_1","function":{"name":"read","arguments":"{}"}}]},"finish_reason":null}]}"#.to_owned(),
        r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#.to_owned(),
    ];
    let refs: Vec<&str> = data.iter().map(String::as_str).collect();
    let quirks: norte_http::Quirks = [
        norte_http::Quirk::ReasoningFormat(norte_http::ReasoningFormat::Structured {
            field: "reasoning_details".to_owned(),
        }),
        norte_http::Quirk::ReasoningReplay(norte_http::ReasoningReplay::ToolCallTurns),
    ]
    .into_iter()
    .collect();
    let mut stream = decode_with(stream_of(&refs), &quirks).expect("adapter");
    let mut events = Vec::new();
    while let Some(event) = futures_util::StreamExt::next(&mut stream).await {
        events.push(event.expect("event"));
    }
    // The reasoning opened a part even though it carried no text.
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::ReasoningStart {
            visibility: norte_core::ReasoningVisibility::Redacted,
            ..
        }
    )));

    let call_id = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::ToolCallStart { call_id, .. } => Some(*call_id),
            _ => None,
        })
        .expect("the tool call started");
    let accumulated = accumulate(events).expect("the stream finishes");
    let reasoning = accumulated
        .parts
        .iter()
        .find_map(|part| match part {
            norte_core::Part::Reasoning(reasoning) => Some(reasoning),
            _ => None,
        })
        .expect("the reasoning part survives accumulation");
    assert!(reasoning.continuity.is_some(), "with its vendor block");

    // And the next request carries it back, under the field the wire reads.
    let assistant = norte_core::Message::new(norte_core::Role::Assistant, accumulated.parts);
    let request = norte_core::ModelRequest::new(
        model().expect("model"),
        vec![
            assistant,
            norte_core::Message::tool(vec![norte_core::ToolResultPart::text(call_id, "ok")]),
        ],
    );
    let body = <norte_openai::OpenAiChat as norte_http::WireAdapter>::new(
        model().expect("model"),
        profile_with(&quirks).expect("profile"),
        norte_core::Capabilities::default(),
    )
    .expect("adapter")
    .request_body(&request)
    .expect("body");
    let replayed = body["messages"][0]["reasoning_details"]
        .as_array()
        .expect("replayed blocks");
    assert_eq!(replayed[0]["id"], "rs_1");
    assert_eq!(replayed[0]["data"], "cipher");
}

#[tokio::test]
async fn an_opaque_block_keeps_its_fields_in_a_token() {
    // What a router sends for an encrypted reasoning block: no text, but an id,
    // a format and the ciphertext itself.
    let encrypted = r#"{"type":"reasoning.encrypted","data":"cipher","id":"rs_1","format":"openai-responses-v1","index":0}"#;
    let data = [
        format!(
            r#"{{"choices":[{{"index":0,"delta":{{"reasoning_details":[{encrypted}],"content":"answer"}},"finish_reason":null}}]}}"#
        ),
        r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#.to_owned(),
    ];
    let refs: Vec<&str> = data.iter().map(String::as_str).collect();
    let quirks: norte_http::Quirks = [norte_http::Quirk::ReasoningFormat(
        norte_http::ReasoningFormat::Structured {
            field: "reasoning_details".to_owned(),
        },
    )]
    .into_iter()
    .collect();
    let mut stream = decode_with(stream_of(&refs), &quirks).expect("adapter");
    let mut events = Vec::new();
    while let Some(event) = futures_util::StreamExt::next(&mut stream).await {
        events.push(event.expect("event"));
    }
    // The answer is text, and the opaque block is continuity, not text.
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::TextDelta { text, .. } if text == "answer"
    )));
    let fragment = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::Continuity { fragment, .. } => Some(fragment.clone()),
            _ => None,
        })
        .expect("the opaque block is kept");
    let token = continuity()
        .expect("continuity")
        .merge(None, fragment)
        .expect("merge");
    let replayed = continuity()
        .expect("continuity")
        .decode(&token)
        .expect("decode");
    assert_eq!(replayed["id"], "rs_1");
    assert_eq!(replayed["data"], "cipher");
    assert_eq!(replayed["format"], "openai-responses-v1");
}

#[tokio::test]
async fn reasoning_content_streams_as_full_reasoning() {
    let events = drain(&[
        r#"{"choices":[{"index":0,"delta":{"reasoning_content":"why"},"finish_reason":null}]}"#,
        r#"{"choices":[{"index":0,"delta":{"content":"because"},"finish_reason":"stop"}]}"#,
    ])
    .await
    .expect("events");
    assert_eq!(
        events[0],
        StreamEvent::ReasoningStart {
            index: 0,
            visibility: ReasoningVisibility::Full,
        }
    );
    assert_eq!(
        events[1],
        StreamEvent::ReasoningDelta {
            index: 0,
            text: "why".to_owned(),
        }
    );
    assert_eq!(
        events[2],
        StreamEvent::TextDelta {
            index: 1,
            text: "because".to_owned()
        }
    );
    assert_eq!(events[3], StreamEvent::Finish(FinishReason::Stop));
}
