//! Text, reasoning and usage.
use serde_json::Value;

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
    let body = norte_openai::OpenAiChat::new(
        norte_http::ServiceBinding::builder(profile_with(&quirks).expect("profile"))
            .build()
            .expect("service")
            .bind_reference(model().expect("model"))
            .expect("binding"),
        norte_core::GenerationCapabilities::builder()
            .reasoning(
                norte_core::Reasoning::builder()
                    .supported(true)
                    .can_disable(true)
                    .build()
                    .expect("caps"),
            )
            .build()
            .expect("caps"),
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
async fn three_encrypted_blocks_all_survive_in_order() {
    let blocks = [
        r#"{"type":"reasoning.encrypted","data":"cipher_A","id":"rs_1","index":0}"#,
        r#"{"type":"reasoning.encrypted","data":"cipher_B","id":"rs_2","index":1}"#,
        r#"{"type":"reasoning.encrypted","data":"cipher_C","id":"rs_3","index":2}"#,
    ];
    let data = [
        format!(
            r#"{{"choices":[{{"index":0,"delta":{{"reasoning_details":[{},{},{}]}},"finish_reason":null}}]}}"#,
            blocks[0], blocks[1], blocks[2]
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
    let events = drain_with(&refs, &quirks).await.expect("events");
    let accumulated = accumulate(events).expect("the stream finishes");
    let replayed: Vec<Value> = accumulated
        .parts
        .iter()
        .filter_map(|part| match part {
            norte_core::Part::Reasoning(reasoning) => reasoning.continuity.as_ref(),
            _ => None,
        })
        .filter_map(|token| continuity().expect("continuity").decode(token).ok())
        .collect();
    let ids: Vec<&str> = replayed
        .iter()
        .filter_map(|block| block.get("id").and_then(Value::as_str))
        .collect();
    assert_eq!(ids, vec!["rs_1", "rs_2", "rs_3"], "every block, in order");
}

#[tokio::test]
async fn a_structured_block_with_text_keeps_its_signature() {
    let block = r#"{"type":"reasoning.text","text":"Analyzing...","id":"rs_1","signature":"sig","index":0}"#;
    let data = [
        format!(
            r#"{{"choices":[{{"index":0,"delta":{{"reasoning_details":[{block}]}},"finish_reason":null}}]}}"#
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
    let events = drain_with(&refs, &quirks).await.expect("events");
    // The text is streamed as reasoning, and the block is kept whole: both.
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::ReasoningDelta { text, .. } if text == "Analyzing..."
    )));
    let accumulated = accumulate(events).expect("the stream finishes");
    let token = accumulated
        .parts
        .iter()
        .find_map(|part| match part {
            norte_core::Part::Reasoning(reasoning) => reasoning.continuity.as_ref(),
            _ => None,
        })
        .expect("the block is kept");
    let block = continuity()
        .expect("continuity")
        .decode(token)
        .expect("decode");
    assert_eq!(block["signature"], "sig");
    assert_eq!(block["id"], "rs_1");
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
