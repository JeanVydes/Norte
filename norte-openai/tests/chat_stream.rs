//! The `Chat Completions` stream mapping: text, reasoning, tool calls, legacy
//! calls, media, citations, logprobs and usage.
//!
//! They drive the public [`decode_stream`](norte_openai::OpenAiChat::decode_stream),
//! the same mapping `Model::stream` feeds once a stream is opened.

use futures_util::StreamExt;
use norte_core::{
    CitationSource, ContinuityAdapter, FinishReason, LogprobValue, MediaKind, ModelId, ModelRef,
    ProviderErrorKind, ProviderId, ReasoningVisibility, StreamEvent, WireFamily,
};
use norte_http::WireAdapter;
use norte_http::{SseEvent, SseStream};
use norte_openai::{OpenAiChat, OpenAiContinuity, WIRE_CHAT};
use serde_json::Value;

fn continuity() -> norte_core::Result<OpenAiContinuity> {
    Ok(OpenAiContinuity::new(WireFamily::new(WIRE_CHAT)?, model()?))
}

fn model() -> norte_core::Result<ModelRef> {
    Ok(ModelRef::new(
        ProviderId::new("openai")?,
        ModelId::new("gpt-4o")?,
    ))
}

/// Decodes one recorded event stream through a real adapter.
fn decode(sse: SseStream) -> norte_core::Result<norte_core::ModelStream> {
    let profile = norte_http::VendorProfile::new(
        model()?.provider,
        WireFamily::new(WIRE_CHAT)?,
        "https://api.openai.com/v1",
    )?;
    Ok(
        <OpenAiChat as WireAdapter>::new(model()?, profile, norte_core::Capabilities::default())?
            .decode_stream(sse),
    )
}

fn stream_of(data: &[&str]) -> SseStream {
    let events: Vec<std::result::Result<SseEvent, norte_core::Error>> = data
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

async fn drain(data: &[&str]) -> norte_core::Result<Vec<StreamEvent>> {
    let mut stream = decode(stream_of(data))?;
    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        events.push(event?);
    }
    Ok(events)
}

async fn drain_partial(data: &[&str]) -> norte_core::Result<Vec<StreamEvent>> {
    let mut results: Vec<_> = decode(stream_of(data))?.collect().await;
    let Some(Err(error)) = results.pop() else {
        return Err(norte_core::Error::Other("missing EOF error".to_owned()));
    };
    assert_eq!(error.provider_kind(), Some(ProviderErrorKind::Decode));
    assert!(error.to_string().contains("unexpected EOF"));
    results.into_iter().collect()
}

/// Loads a recorded transcript — a JSON array of SSE `data` payloads — and
/// maps it through the wire, so live-provider behaviour is pinned hermetically
/// (FR-TEST-2).
async fn drain_fixture(fixture: &str) -> norte_core::Result<Vec<StreamEvent>> {
    let data: Vec<String> = serde_json::from_str(fixture)?;
    let refs: Vec<&str> = data.iter().map(String::as_str).collect();
    drain(&refs).await
}

#[tokio::test]
async fn recorded_transcript_pins_the_critical_path() {
    let events = drain_fixture(include_str!("../fixtures/openai.chat.json"))
        .await
        .expect("events");
    let text: String = events
        .iter()
        .filter_map(|event| match event {
            StreamEvent::TextDelta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "Hello, world");
    let reasoning: String = events
        .iter()
        .filter_map(|event| match event {
            StreamEvent::ReasoningDelta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(reasoning.contains("Hello, world"));
    let usage = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::Usage(usage) => Some(usage.clone()),
            _ => None,
        })
        .expect("usage");
    assert_eq!(usage.input_tokens, Some(23));
    assert_eq!(usage.output_tokens, Some(91));
    assert_eq!(usage.reasoning_tokens, Some(86));
    assert_eq!(usage.cache_read_tokens, Some(0));
    let finish = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::Finish(reason) => Some(reason.clone()),
            _ => None,
        })
        .expect("finish");
    assert_eq!(finish, FinishReason::Stop);
}

#[tokio::test]
async fn the_response_id_of_the_chunk_is_surfaced() {
    let events = drain(&[
        r#"{"id":"gen-123","choices":[{"index":0,"delta":{"content":"hi"},"finish_reason":"stop"}]}"#,
    ])
    .await.expect("events");
    assert!(
        events.iter().any(|event| matches!(
            event,
            StreamEvent::ResponseMetadata { provider_response_id: Some(id), .. } if id == "gen-123"
        )),
        "{events:?}"
    );
}

#[tokio::test]
async fn reports_the_model_from_the_chat_response_schema() {
    let events = drain(&[
        r#"{"model":"openai/model-revision","choices":[]}"#,
        r#"{"choices":[{"finish_reason":"stop","delta":{}}]}"#,
    ])
    .await
    .expect("events");
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::ResponseMetadata { resolved_model: Some(model), .. }
            if model == "openai/model-revision"
    )));
}

#[tokio::test]
async fn content_tool_calls_usage_and_finish_decode() {
    let events = drain(&[
        r#"{"choices":[{"index":0,"delta":{"content":"hi"},"finish_reason":null}]}"#,
        r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_1","function":{"name":"lookup","arguments":"{\"q\":"}}]},"finish_reason":null}]}"#,
        r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"1}"}}]},"finish_reason":null}]}"#,
        r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#,
        r#"{"choices":[],"usage":{"prompt_tokens":3,"completion_tokens":2,"completion_tokens_details":{"reasoning_tokens":1}}}"#,
        "[DONE]",
    ])
    .await.expect("events");
    assert_eq!(
        events[0],
        StreamEvent::TextDelta {
            index: 1,
            text: "hi".to_owned()
        }
    );
    let StreamEvent::ToolCallStart { index, name, .. } = &events[1] else {
        panic!("expected tool call start");
    };
    assert_eq!(*index, 1000);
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
        .expect("continuity")
        .decode(
            &continuity()
                .expect("continuity")
                .merge(None, fragment.expect("fragment"))
                .expect("merge"),
        )
        .expect("decode");
    assert_eq!(decoded["call_id"], "call_1");
    assert!(events.contains(&StreamEvent::Finish(FinishReason::ToolCalls)));
    let usage = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::Usage(usage) => Some(usage),
            _ => None,
        })
        .expect("usage");
    assert_eq!(usage.input_tokens, Some(3));
    assert_eq!(usage.output_tokens, Some(2));
    assert_eq!(usage.reasoning_tokens, Some(1));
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

#[tokio::test]
async fn mapped_counters_are_preserved_and_unmodelled_ones_survive() {
    let events = drain_partial(&[
        r#"{"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":4,"total_tokens":14,"cost":0.0000012,"is_byok":false,"prompt_tokens_details":{"cached_tokens":2,"cache_write_tokens":1,"audio_tokens":3,"text_tokens":5,"image_tokens":2,"video_tokens":0},"cost_details":{"upstream_inference_cost":0.0000012},"completion_tokens_details":{"reasoning_tokens":1,"audio_tokens":2,"text_tokens":1,"accepted_prediction_tokens":1,"rejected_prediction_tokens":0}}}"#,
    ])
    .await.expect("events");
    let usage = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::Usage(usage) => Some(usage),
            _ => None,
        })
        .expect("usage");
    assert_eq!(usage.input_tokens, Some(10));
    assert_eq!(usage.audio_input_tokens, Some(3));
    assert_eq!(usage.audio_output_tokens, Some(2));
    assert_eq!(usage.cache_read_tokens, Some(2));
    assert_eq!(usage.cache_write_tokens, Some(1));
    assert_eq!(usage.extension.get("prompt_text_tokens"), Some(&5));
    assert_eq!(usage.extension.get("prompt_image_tokens"), Some(&2));
    assert_eq!(usage.extension.get("completion_text_tokens"), Some(&1));
    assert_eq!(usage.extension.get("accepted_prediction_tokens"), Some(&1));
    assert_eq!(usage.extension.get("rejected_prediction_tokens"), Some(&0));
    // The counters the neutral vocabulary does not name survive verbatim:
    // the price the request actually cost, and the vendor's own breakdown.
    assert_eq!(
        usage.vendor.get("cost").and_then(Value::as_f64),
        Some(0.000_001_2)
    );
    assert_eq!(
        usage.vendor.get("is_byok").and_then(Value::as_bool),
        Some(false)
    );
    assert_eq!(
        usage.vendor.get("total_tokens").and_then(Value::as_u64),
        Some(14)
    );
    assert!(usage.vendor.contains_key("cost_details"));
    // A claimed counter is removed, never duplicated.
    assert!(!usage.vendor.contains_key("prompt_tokens"));
    assert!(!usage.vendor.contains_key("completion_tokens"));
    // `prompt_tokens_details` keeps only the video counter no field claims.
    let details = usage
        .vendor
        .get("prompt_tokens_details")
        .expect("leftover details");
    assert_eq!(details.get("video_tokens").and_then(Value::as_u64), Some(0));
    assert!(
        !details
            .as_object()
            .expect("object")
            .contains_key("cached_tokens")
    );
    // The completion details were fully claimed, so they are pruned away.
    assert!(!usage.vendor.contains_key("completion_tokens_details"));
}

#[tokio::test]
async fn refusal_content_streams_as_a_refusal_part() {
    let events = drain(&[
        r#"{"choices":[{"index":0,"delta":{"refusal":"I can"},"finish_reason":null}]}"#,
        r#"{"choices":[{"index":0,"delta":{"refusal":"not help"},"finish_reason":"stop"}]}"#,
    ])
    .await
    .expect("events");
    assert_eq!(
        events[0],
        StreamEvent::RefusalDelta {
            index: 2,
            text: "I can".to_owned(),
        }
    );
    assert_eq!(
        events[1],
        StreamEvent::RefusalDelta {
            index: 2,
            text: "not help".to_owned(),
        }
    );
    assert_eq!(events[2], StreamEvent::Finish(FinishReason::Stop));
}

#[tokio::test]
async fn the_legacy_function_call_shape_becomes_a_tool_call() {
    let events = drain(&[
        r#"{"choices":[{"index":0,"delta":{"function_call":{"name":"lookup","arguments":"{\"q\":"}},"finish_reason":null}]}"#,
        r#"{"choices":[{"index":0,"delta":{"function_call":{"arguments":"1}"}},"finish_reason":"function_call"}]}"#,
    ])
    .await.expect("events");
    let StreamEvent::ToolCallStart { index, name, .. } = &events[0] else {
        panic!("expected tool call start");
    };
    assert_eq!(*index, 999);
    assert_eq!(name, "lookup");
    let arguments: String = events
        .iter()
        .filter_map(|event| match event {
            StreamEvent::ToolCallDelta { arguments, .. } => Some(arguments.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(arguments, r#"{"q":1}"#);
    assert!(events.contains(&StreamEvent::Finish(FinishReason::ToolCalls)));
}

#[tokio::test]
async fn streamed_audio_output_is_materialized_with_its_id_and_transcript() {
    let events = drain(&[
        r#"{"choices":[{"index":0,"delta":{"audio":{"id":"audio_1","transcript":"hi","data":"AQID"}},"finish_reason":null}]}"#,
        r#"{"choices":[{"index":0,"delta":{"audio":{"transcript":" there","data":"BAU="}},"finish_reason":null}]}"#,
        r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#,
    ])
    .await.expect("events");
    let StreamEvent::MediaStart {
        index, kind, mime, ..
    } = &events[0]
    else {
        panic!("expected media start");
    };
    assert_eq!(*index, 3);
    assert_eq!(*kind, MediaKind::Audio);
    assert_eq!(mime.as_str(), "audio/pcm16");
    assert_eq!(
        events[1],
        StreamEvent::MediaChunk {
            index: 3,
            bytes: vec![1, 2, 3],
            last: false,
        }
    );
    assert_eq!(
        events[2],
        StreamEvent::MediaChunk {
            index: 3,
            bytes: vec![4, 5],
            last: false,
        }
    );
    let StreamEvent::MediaMetadata { index, metadata } = &events[3] else {
        panic!("expected media metadata");
    };
    assert_eq!(*index, 3);
    assert_eq!(metadata.transcript.as_deref(), Some("hi there"));
    assert_eq!(
        metadata
            .extension
            .get("openai.audio_id")
            .and_then(Value::as_str),
        Some("audio_1")
    );
    assert_eq!(
        events[4],
        StreamEvent::MediaChunk {
            index: 3,
            bytes: Vec::new(),
            last: true,
        }
    );
    assert_eq!(events[5], StreamEvent::Finish(FinishReason::Stop));
}

#[tokio::test]
async fn inline_errors_surface_as_provider_errors() {
    let mut stream = decode(stream_of(&[
        r#"{"error":{"code":"invalid_request_error","message":"bad"}}"#,
    ]))
    .expect("decoder");
    let error = stream.next().await.expect("some").expect_err("error");
    assert_eq!(error.provider_kind(), Some(ProviderErrorKind::Other));
}

#[tokio::test]
async fn url_citation_annotations_become_citations() {
    let events = drain_partial(&[
        r#"{"choices":[{"delta":{"content":"see ","annotations":[{"type":"url_citation","url_citation":{"url":"https://example.test","title":"Example","start_index":0,"end_index":3}}]}}]}"#,
    ])
    .await.expect("events");
    let StreamEvent::TextDelta { index, text } = &events[0] else {
        panic!("expected a text delta");
    };
    // The citation lands on the text part it annotates.
    let text_index = *index;
    assert_eq!(text, "see ");
    let StreamEvent::Citation { index, citation } = &events[1] else {
        panic!("expected a citation");
    };
    assert_eq!(*index, text_index);
    assert_eq!(
        citation.source,
        CitationSource::Url("https://example.test".to_owned())
    );
    assert_eq!(citation.title.as_deref(), Some("Example"));
}

#[tokio::test]
async fn done_sentinel_is_ignored() {
    assert!(
        drain_partial(&["[DONE]"]).await.expect("events").is_empty(),
        "the done sentinel yields no event"
    );
}

#[tokio::test]
async fn logprobs_decode_for_the_text_and_refusal_parts() {
    let events = drain_partial(&[
        r#"{"choices":[{"index":0,"delta":{"content":"H"},"logprobs":{"content":[{"token":"H","logprob":-0.25,"bytes":[72],"top_logprobs":[{"token":"h","logprob":-1.5,"bytes":[104],"vendor_field":7}]}]},"finish_reason":null}]}"#,
        r#"{"choices":[{"index":0,"delta":{"refusal":"no"},"logprobs":{"refusal":[{"token":"no","logprob":-0.1,"bytes":[110,111],"top_logprobs":[]}]},"finish_reason":null}]}"#,
    ])
    .await.expect("events");

    let entries = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::Logprobs { index, entries } if *index == 1 => Some(entries),
            _ => None,
        })
        .expect("text logprobs");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].token, "H");
    assert_eq!(entries[0].logprob, LogprobValue::new(-0.25));
    assert_eq!(entries[0].bytes, Some(vec![72]));
    assert_eq!(entries[0].alternatives.len(), 1);
    assert_eq!(entries[0].alternatives[0].token, "h");
    assert_eq!(entries[0].alternatives[0].logprob, LogprobValue::new(-1.5));
    assert_eq!(entries[0].alternatives[0].bytes, Some(vec![104]));
    assert_eq!(
        entries[0].alternatives[0].extension.get("vendor_field"),
        Some(&serde_json::json!(7)),
        "unmodelled vendor fields survive"
    );

    let refusal = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::Logprobs { index, entries } if *index == 2 => Some(entries),
            _ => None,
        })
        .expect("refusal logprobs");
    assert_eq!(refusal[0].token, "no");
    assert_eq!(refusal[0].bytes, Some(vec![110, 111]));
}

#[tokio::test]
async fn an_entry_without_a_probability_is_dropped() {
    let events = drain_partial(&[
        r#"{"choices":[{"index":0,"delta":{"content":"x"},"logprobs":{"content":[{"token":"x"}]},"finish_reason":null}]}"#,
    ])
    .await.expect("events");
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, StreamEvent::Logprobs { .. })),
        "a malformed entry is skipped rather than guessed at"
    );
}
