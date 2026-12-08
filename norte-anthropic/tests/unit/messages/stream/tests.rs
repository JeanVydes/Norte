use super::*;
use futures_util::StreamExt;
use norte_core::{ContinuityAdapter, ModelId, ModelRef, ProviderId, WireFamily};
use norte_http::SseEvent;

use crate::WIRE_MESSAGES;

fn continuity() -> AnthropicContinuity {
    let model = ModelRef::new(
        ProviderId::new("anthropic").expect("provider"),
        ModelId::new("claude-sonnet-4").expect("model"),
    );
    AnthropicContinuity::new(WireFamily::new(WIRE_MESSAGES).expect("family"), model)
}

fn stream_of(data: &[&str]) -> SseStream {
    let events: Vec<Result<SseEvent>> = data
        .iter()
        .map(|data| {
            Ok(SseEvent {
                data: (*data).to_owned(),
                ..SseEvent::default()
            })
        })
        .collect();
    Box::pin(futures_util::stream::iter(events))
}

async fn drain(data: &[&str]) -> Vec<StreamEvent> {
    let mut stream = map(stream_of(data), continuity(), &norte_http::Quirks::new());
    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        events.push(event.expect("event"));
    }
    events
}

async fn drain_partial(data: &[&str]) -> Vec<StreamEvent> {
    let mut results: Vec<_> = map(stream_of(data), continuity(), &norte_http::Quirks::new())
        .collect()
        .await;
    let error = results
        .pop()
        .expect("EOF error")
        .expect_err("missing Finish");
    assert_eq!(error.provider_kind(), Some(ProviderErrorKind::Decode));
    assert!(error.to_string().contains("unexpected EOF"));
    results
        .into_iter()
        .collect::<Result<Vec<_>>>()
        .expect("decoded events")
}

/// Loads a recorded transcript — a JSON array of SSE `data` payloads — and
/// maps it through the wire, so live-provider behaviour is pinned hermetically
/// (FR-TEST-2).
async fn drain_fixture(fixture: &str) -> Vec<StreamEvent> {
    let data: Vec<String> = serde_json::from_str(fixture).expect("fixture json");
    let refs: Vec<&str> = data.iter().map(String::as_str).collect();
    drain(&refs).await
}

#[tokio::test]
async fn recorded_transcript_pins_the_critical_path() {
    let events = drain_fixture(include_str!("../../../../fixtures/anthropic.messages.json")).await;
    let text: String = events
        .iter()
        .filter_map(|event| match event {
            StreamEvent::TextDelta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "Hello, world");
    // Anthropic streams usage cumulatively: input/cache arrive on
    // `message_start`, output on `message_delta`. Fold the last Some per field.
    let mut input = None;
    let mut cache_read = None;
    let mut output = None;
    for event in &events {
        if let StreamEvent::Usage(usage) = event {
            input = usage.input_tokens.or(input);
            cache_read = usage.cache_read_tokens.or(cache_read);
            output = usage.output_tokens.or(output);
        }
    }
    assert_eq!(input, Some(14));
    assert_eq!(cache_read, Some(4));
    assert_eq!(output, Some(2));
    assert_eq!(
        events.last(),
        Some(&StreamEvent::Finish(FinishReason::Stop))
    );
}

#[tokio::test]
async fn text_and_usage_decode_with_cumulative_accounting() {
    let events = drain(&[
        r#"{"type":"message_start","message":{"usage":{"input_tokens":10,"cache_read_input_tokens":4}}}"#,
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"text"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hel"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"lo"}}"#,
        r#"{"type":"content_block_stop","index":0}"#,
        r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":2}}"#,
        r#"{"type":"message_stop"}"#,
    ])
    .await;
    assert_eq!(events[1], StreamEvent::TextStart { index: 0 });
    assert_eq!(
        events[2],
        StreamEvent::TextDelta {
            index: 0,
            text: "Hel".to_owned()
        }
    );
    assert_eq!(
        events[3],
        StreamEvent::TextDelta {
            index: 0,
            text: "lo".to_owned()
        }
    );
    let usage = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::Usage(usage) => Some(usage),
            _ => None,
        })
        .expect("usage");
    assert_eq!(usage.input_tokens, Some(14));
    assert_eq!(usage.cache_read_tokens, Some(4));
    assert_eq!(
        events.last(),
        Some(&StreamEvent::Finish(FinishReason::Stop))
    );
}

#[tokio::test]
async fn a_renamed_usage_counter_is_claimed_under_its_neutral_name() {
    let aliases = [("promptTokenCount".to_owned(), "input_tokens".to_owned())]
        .into_iter()
        .collect();
    let quirks: norte_http::Quirks = [norte_http::Quirk::UsageFieldAliases { fields: aliases }]
        .into_iter()
        .collect();
    let mut stream = map(
        stream_of(&[
            r#"{"type":"message_start","message":{"usage":{"promptTokenCount":7}}}"#,
            r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":1}}"#,
        ]),
        continuity(),
        &quirks,
    );
    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        events.push(event.expect("event"));
    }
    let usage = events
        .iter()
        .rev()
        .find_map(|event| match event {
            StreamEvent::Usage(usage) => Some(usage),
            _ => None,
        })
        .expect("usage");
    assert_eq!(usage.input_tokens, Some(7));
    assert!(!usage.vendor.contains_key("promptTokenCount"));
}

#[tokio::test]
async fn reports_the_model_from_the_messages_schema() {
    let events = drain(&[
        r#"{"type":"message_start","message":{"model":"claude-revision","usage":{"input_tokens":1}}}"#,
        r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":1}}"#,
        r#"{"type":"message_stop"}"#,
    ])
    .await;
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::ResponseMetadata { resolved_model: Some(model), .. }
            if model == "claude-revision"
    )));
}

#[tokio::test]
async fn thinking_tokens_are_reported_beside_output_tokens() {
    let events = drain(&[
        r#"{"type":"message_start","message":{"usage":{"input_tokens":10}}}"#,
        r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":5,"output_tokens_details":{"thinking_tokens":3}}}"#,
    ])
    .await;
    let usage = events
        .iter()
        .rev()
        .find_map(|event| match event {
            StreamEvent::Usage(usage) => Some(usage),
            _ => None,
        })
        .expect("usage");
    assert_eq!(usage.output_tokens, Some(5));
    assert_eq!(usage.reasoning_tokens, Some(3));
    assert!(!usage.vendor.contains_key("output_tokens_details"));
}

#[tokio::test]
async fn usage_fields_the_vocabulary_does_not_name_survive_the_merge() {
    let events = drain(&[
        r#"{"type":"message_start","message":{"usage":{"input_tokens":10,"cache_read_input_tokens":4,"cache_creation_input_tokens":1,"cache_creation":{"ephemeral_5m_input_tokens":1,"ephemeral_1h_input_tokens":0},"service_tier":"standard"}}}"#,
        r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":2,"cost":0.00042}}"#,
    ])
    .await;
    let reported = events
        .iter()
        .rev()
        .find_map(|event| match event {
            StreamEvent::Usage(usage) => Some(usage),
            _ => None,
        })
        .expect("usage");
    assert_eq!(reported.input_tokens, Some(15));
    // The whole prompt: 10 uncached + 4 read + 1 written.
    assert_eq!(reported.output_tokens, Some(2));
    assert_eq!(reported.cache_read_tokens, Some(4));
    assert_eq!(reported.cache_write_tokens, Some(1));
    // The cache breakdown and the tier are not in the neutral vocabulary, and
    // a later payload adds a field instead of replacing the earlier ones.
    assert!(reported.vendor.contains_key("cache_creation"));
    assert_eq!(
        reported.vendor.get("service_tier").and_then(Value::as_str),
        Some("standard")
    );
    assert_eq!(
        reported.vendor.get("cost").and_then(Value::as_f64),
        Some(0.00042)
    );
    // A claimed counter is read out, never duplicated.
    assert!(!reported.vendor.contains_key("input_tokens"));
    assert!(!reported.vendor.contains_key("cache_read_input_tokens"));
    assert!(!reported.vendor.contains_key("cache_creation_input_tokens"));
}

#[tokio::test]
async fn tool_use_streams_arguments_and_keeps_the_vendor_id() {
    let events = drain(&[
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_1","name":"lookup"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"q\":"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"1}"}}"#,
        r#"{"type":"content_block_stop","index":0}"#,
        r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":5}}"#,
    ])
    .await;
    let StreamEvent::ToolCallStart { name, .. } = &events[0] else {
        panic!("expected tool call start");
    };
    assert_eq!(name, "lookup");
    let mut arguments = String::new();
    let mut fragment = None;
    for event in &events {
        match event {
            StreamEvent::ToolCallDelta {
                arguments: delta, ..
            } => arguments.push_str(delta),
            StreamEvent::Continuity {
                fragment: value, ..
            } => fragment = Some(value.clone()),
            _ => {}
        }
    }
    assert_eq!(arguments, r#"{"q":1}"#);
    let decoded = continuity()
        .decode(
            &continuity()
                .merge(None, fragment.expect("fragment"))
                .expect("merge"),
        )
        .expect("decode");
    assert_eq!(decoded["tool_use_id"], "toolu_1");
    assert_eq!(
        events.last(),
        Some(&StreamEvent::Finish(FinishReason::ToolCalls))
    );
}

#[tokio::test]
async fn thinking_settles_into_a_replayable_block() {
    let events = drain_partial(&[
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"why"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"sig"}}"#,
        r#"{"type":"content_block_stop","index":0}"#,
    ])
    .await;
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
            text: "why".to_owned()
        }
    );
    let StreamEvent::Continuity { fragment, .. } = &events[2] else {
        panic!("expected continuity");
    };
    let decoded = continuity()
        .decode(&continuity().merge(None, fragment.clone()).expect("merge"))
        .expect("decode");
    assert_eq!(decoded["thinking"], "why");
    assert_eq!(decoded["signature"], "sig");
}

#[tokio::test]
async fn provider_server_tool_use_becomes_a_typed_call() {
    let events = drain_partial(&[
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"server_tool_use","id":"srvtoolu_1","name":"web_search","input":{}}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"query\":\"rust\"}"}}"#,
        r#"{"type":"content_block_stop","index":0}"#,
    ])
    .await;
    let StreamEvent::ProviderToolCall { tool, input, .. } = &events[1] else {
        panic!("expected a provider tool call, got {events:?}");
    };
    assert_eq!(tool.namespace, "anthropic");
    assert_eq!(tool.name, "web_search");
    assert_eq!(input["query"], "rust");
    assert!(matches!(
        events[0],
        StreamEvent::Continuity { index: 0, .. }
    ));
}

#[tokio::test]
async fn a_provider_result_correlates_with_its_call() {
    let events = drain_partial(&[
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"server_tool_use","id":"srvtoolu_1","name":"web_search","input":{"query":"rust"}}}"#,
        r#"{"type":"content_block_stop","index":0}"#,
        r#"{"type":"content_block_start","index":1,"content_block":{"type":"web_search_tool_result","tool_use_id":"srvtoolu_1","content":[{"type":"web_search_result","title":"Rust","url":"https://rust-lang.org"}]}}"#,
        r#"{"type":"content_block_stop","index":1}"#,
    ])
    .await;
    let StreamEvent::ProviderToolCall { call_id, .. } = &events[1] else {
        panic!("expected a call, got {events:?}");
    };
    let StreamEvent::ProviderToolResult {
        call_id: result_id,
        tool,
        output,
        ..
    } = &events[3]
    else {
        panic!("expected a result, got {events:?}");
    };
    assert_eq!(result_id, call_id);
    assert_eq!(tool.name, "web_search");
    assert_eq!(output[0]["url"], "https://rust-lang.org");
}

#[tokio::test]
async fn unknown_blocks_round_trip_as_extensions() {
    let events = drain_partial(&[
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"container_upload","file_id":"file_1"}}"#,
        r#"{"type":"content_block_stop","index":0}"#,
    ])
    .await;
    let StreamEvent::Part { part, .. } = &events[0] else {
        panic!("expected an extension part");
    };
    let Part::Extension(extension) = part else {
        panic!("expected an extension");
    };
    assert_eq!(extension.namespace, "anthropic");
    assert_eq!(extension.data["type"], "container_upload");
    assert_eq!(extension.data["file_id"], "file_1");
}

#[tokio::test]
async fn char_citations_become_neutral_ranges() {
    let events = drain_partial(&[
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"text"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Rust is fast"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"citations_delta","citation":{"type":"char_location","cited_text":"Rust","document_index":0,"document_title":"intro.txt","start_char_index":0,"end_char_index":4}}}"#,
        r#"{"type":"content_block_stop","index":0}"#,
    ])
    .await;
    let StreamEvent::Citation { index, citation } = &events[2] else {
        panic!("expected a citation");
    };
    assert_eq!(*index, 0);
    assert_eq!(citation.source, CitationSource::Range { start: 0, end: 4 });
    assert_eq!(citation.title.as_deref(), Some("intro.txt"));
}

#[tokio::test]
async fn search_result_citations_become_urls() {
    let events = drain_partial(&[
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"text"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"citations_delta","citation":{"type":"search_result_location","cited_text":"x","source":"https://example.test","title":"Example"}}}"#,
    ])
    .await;
    let StreamEvent::Citation { citation, .. } = &events[1] else {
        panic!("expected a citation");
    };
    assert_eq!(
        citation.source,
        CitationSource::Url("https://example.test".to_owned())
    );
    assert_eq!(citation.title.as_deref(), Some("Example"));
}

#[tokio::test]
async fn unknown_citations_keep_the_vendor_payload() {
    let events = drain_partial(&[
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"text"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"citations_delta","citation":{"type":"future_location","token":"abc"}}}"#,
    ])
    .await;
    let StreamEvent::Citation { citation, .. } = &events[1] else {
        panic!("expected a citation");
    };
    let CitationSource::Extension { namespace, data } = &citation.source else {
        panic!("expected an extension source");
    };
    assert_eq!(namespace, "anthropic");
    assert_eq!(data["token"], "abc");
}

#[tokio::test]
async fn failures_surface_as_provider_errors() {
    for (kind, expected) in [
        ("overloaded_error", ProviderErrorKind::ModelOverloaded),
        ("api_error", ProviderErrorKind::ServerError),
        ("rate_limit_error", ProviderErrorKind::RateLimited),
        ("invalid_request_error", ProviderErrorKind::InvalidRequest),
    ] {
        let payload = format!(r#"{{"type":"error","error":{{"type":"{kind}","message":"busy"}}}}"#);
        let mut stream = map(
            stream_of(&[payload.as_str()]),
            continuity(),
            &norte_http::Quirks::new(),
        );
        let error = stream.next().await.expect("some").expect_err("error");
        assert_eq!(error.provider_kind(), Some(expected), "{kind}");
    }
}

#[test]
fn a_context_window_stop_is_truncation() {
    assert_eq!(
        finish_reason("model_context_window_exceeded"),
        FinishReason::Length
    );
}
