//! The `Responses` stream mapping, by domain: text, reasoning, tool calls,
//! media, citations, provider tools, logprobs and the transport metadata.
//!
//! They drive the public
//! [`decode_stream`](norte_openai::responses::OpenAiResponses::decode_stream), the
//! same mapping `Model::stream` feeds once a stream is opened.

use futures_util::StreamExt;
use norte_core::{
    CitationSource, ContinuityAdapter, FinishReason, LogprobValue, MediaKind, ModelId, ModelRef,
    Part, ProviderErrorKind, ProviderId, ReasoningVisibility, RefusalPart, StreamEvent, WireFamily,
};
use norte_http::{SseEvent, SseStream};
use norte_openai::{OpenAiContinuity, WIRE_RESPONSES};
use serde_json::Value;

fn continuity() -> norte_core::Result<OpenAiContinuity> {
    let model = ModelRef::new(ProviderId::new("openai")?, ModelId::new("gpt-5")?);
    Ok(OpenAiContinuity::new(
        WireFamily::new(WIRE_RESPONSES)?,
        model,
    ))
}

/// Decodes one recorded event stream through a real adapter, the way a host
/// would once its transport has opened the stream.
fn decode(sse: SseStream) -> norte_core::Result<norte_core::ModelStream> {
    let reference = ModelRef::new(ProviderId::new("openai")?, ModelId::new("gpt-5")?);
    let profile = norte_http::VendorProfile::new(
        reference.provider.clone(),
        WireFamily::new(WIRE_RESPONSES)?,
        "https://api.openai.com/v1",
    )?;
    let adapter = <norte_openai::responses::OpenAiResponses as norte_http::WireAdapter>::new(
        reference,
        profile,
        norte_core::Capabilities::default(),
    )?;
    Ok(norte_http::WireAdapter::decode_stream(&adapter, sse))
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
    let events = drain_fixture(include_str!("../fixtures/openai.responses.json"))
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
    let usage = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::Usage(usage) => Some(usage),
            _ => None,
        })
        .expect("usage");
    assert_eq!(usage.input_tokens, Some(12));
    assert_eq!(usage.output_tokens, Some(3));
    assert_eq!(usage.cache_read_tokens, Some(8));
    assert_eq!(
        events.last(),
        Some(&StreamEvent::Finish(FinishReason::Stop))
    );
}

#[tokio::test]
async fn the_response_envelope_id_is_surfaced() {
    let events = drain(&[
        r#"{"type":"response.created","response":{"id":"resp_1","status":"in_progress"}}"#,
        r#"{"type":"response.completed","response":{"id":"resp_1","status":"completed","usage":{}}}"#,
    ])
    .await.expect("events");
    assert!(
        events.iter().any(|event| matches!(
            event,
            StreamEvent::ResponseMetadata { provider_response_id: Some(id), .. } if id == "resp_1"
        )),
        "{events:?}"
    );
}

#[tokio::test]
async fn reports_the_model_from_the_responses_schema() {
    let events = drain(&[
        r#"{"type":"response.completed","response":{"model":"gpt-revision","status":"completed","usage":{}}}"#,
    ])
    .await.expect("events");
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::ResponseMetadata { resolved_model: Some(model), .. }
            if model == "gpt-revision"
    )));
}

#[tokio::test]
async fn text_deltas_and_usage_survive_the_decode() {
    let events = drain(&[
        r#"{"type":"response.output_text.delta","output_index":0,"delta":"Hel"}"#,
        r#"{"type":"response.output_text.delta","output_index":0,"delta":"lo"}"#,
        r#"{"type":"response.completed","response":{"status":"completed","usage":{"input_tokens":7,"output_tokens":2,"total_tokens":9,"input_tokens_details":{"cached_tokens":3,"cache_write_tokens":1,"text_tokens":5,"image_tokens":2},"output_tokens_details":{"reasoning_tokens":1}}}}"#,
    ])
    .await.expect("events");
    assert_eq!(
        events[0],
        StreamEvent::TextDelta {
            index: 0,
            text: "Hel".to_owned()
        }
    );
    assert_eq!(
        events[1],
        StreamEvent::TextDelta {
            index: 0,
            text: "lo".to_owned()
        }
    );
    let StreamEvent::Usage(usage) = &events[2] else {
        panic!("expected usage");
    };
    assert_eq!(usage.input_tokens, Some(7));
    assert_eq!(usage.output_tokens, Some(2));
    assert_eq!(usage.cache_read_tokens, Some(3));
    assert_eq!(usage.cache_write_tokens, Some(1));
    assert_eq!(usage.reasoning_tokens, Some(1));
    // No field of this family is named by the neutral vocabulary, so they
    // survive in `vendor` rather than dying at the parser.
    assert_eq!(
        usage.vendor.get("total_tokens").and_then(Value::as_u64),
        Some(9)
    );
    let details = usage
        .vendor
        .get("input_tokens_details")
        .expect("leftover details");
    assert_eq!(details.get("text_tokens").and_then(Value::as_u64), Some(5));
    assert_eq!(details.get("image_tokens").and_then(Value::as_u64), Some(2));
    assert_eq!(events[3], StreamEvent::Finish(FinishReason::Stop));
}

#[tokio::test]
async fn function_calls_carry_their_vendor_identity() {
    let events = drain(&[
        r#"{"type":"response.output_item.added","output_index":0,"item":{"type":"function_call","name":"lookup"}}"#,
        r#"{"type":"response.function_call_arguments.delta","output_index":0,"delta":"{\"q\":"}"#,
        r#"{"type":"response.function_call_arguments.delta","output_index":0,"delta":"1}"}"#,
        r#"{"type":"response.output_item.done","output_index":0,"item":{"type":"function_call","id":"fc_1","call_id":"call_1","name":"lookup","arguments":"{\"q\":1}"}}"#,
        r#"{"type":"response.completed","response":{"status":"completed","usage":{}}}"#,
    ])
    .await.expect("events");
    let StreamEvent::ToolCallStart { index, name, .. } = &events[0] else {
        panic!("expected tool call start");
    };
    assert_eq!(*index, 0);
    assert_eq!(name, "lookup");
    let mut arguments = String::new();
    let mut fragment = None;
    for event in &events[1..] {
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
    assert_eq!(
        events.last(),
        Some(&StreamEvent::Finish(FinishReason::ToolCalls))
    );
}

#[tokio::test]
async fn reasoning_summary_streams_then_settles_with_continuity() {
    let events = drain(&[
        r#"{"type":"response.output_item.added","output_index":0,"item":{"type":"reasoning","id":"rs_1","summary":[]}}"#,
        r#"{"type":"response.reasoning_summary_text.delta","output_index":0,"delta":"think"}"#,
        r#"{"type":"response.output_item.done","output_index":0,"item":{"type":"reasoning","id":"rs_1","summary":[{"type":"summary_text","text":"think"}],"encrypted_content":"enc"}}"#,
        r#"{"type":"response.completed","response":{"status":"completed","usage":{}}}"#,
    ])
    .await.expect("events");
    assert_eq!(
        events[0],
        StreamEvent::ReasoningStart {
            index: 0,
            visibility: ReasoningVisibility::Summary,
        }
    );
    assert_eq!(
        events[1],
        StreamEvent::ReasoningDelta {
            index: 0,
            text: "think".to_owned()
        }
    );
    let StreamEvent::Continuity { fragment, .. } = &events[2] else {
        panic!("expected continuity");
    };
    let decoded = continuity()
        .expect("continuity")
        .decode(
            &continuity()
                .expect("continuity")
                .merge(None, fragment.clone())
                .expect("merge"),
        )
        .expect("decode");
    assert_eq!(decoded["encrypted_content"], "enc");
}

#[tokio::test]
async fn incomplete_responses_finish_as_length() {
    let events = drain(&[
        r#"{"type":"response.output_text.delta","output_index":0,"delta":"partial"}"#,
        r#"{"type":"response.incomplete","response":{"status":"incomplete","incomplete_details":{"reason":"max_output_tokens"},"usage":{}}}"#,
    ])
    .await.expect("events");
    assert_eq!(
        events.last(),
        Some(&StreamEvent::Finish(FinishReason::Length))
    );
}

#[tokio::test]
async fn image_generation_output_is_materialized() {
    let events = drain_partial(&[
        r#"{"type":"response.output_item.done","output_index":0,"item":{"type":"image_generation_call","result":"AQID","status":"completed","size":"16x16"}}"#,
    ])
    .await.expect("events");
    let StreamEvent::MediaStart {
        kind,
        mime,
        metadata,
        ..
    } = &events[0]
    else {
        panic!("expected media start");
    };
    assert_eq!(*kind, MediaKind::Image);
    assert_eq!(mime.as_str(), "image/png");
    assert_eq!(metadata.width, Some(16));
    assert_eq!(metadata.height, Some(16));
    assert_eq!(
        events[1],
        StreamEvent::MediaChunk {
            index: 0,
            bytes: vec![1, 2, 3],
            last: true,
        }
    );
}

#[tokio::test]
async fn streamed_refusal_becomes_a_refusal_part() {
    let events = drain_partial(&[
        r#"{"type":"response.refusal.delta","output_index":0,"content_index":0,"delta":"I can"}"#,
        r#"{"type":"response.refusal.done","output_index":0,"content_index":0,"refusal":"I cannot help"}"#,
    ])
    .await.expect("events");
    assert_eq!(
        events[0],
        StreamEvent::RefusalDelta {
            index: 0,
            text: "I can".to_owned(),
        }
    );
    assert_eq!(
        events[1],
        StreamEvent::Part {
            index: 0,
            part: Part::Refusal(RefusalPart {
                text: "I cannot help".to_owned(),
            }),
        }
    );
}

#[tokio::test]
async fn streamed_audio_output_is_materialized() {
    let events = drain_partial(&[
        r#"{"type":"response.audio.transcript.delta","response_id":"r","delta":"hello"}"#,
        r#"{"type":"response.audio.delta","response_id":"r","delta":"AQID"}"#,
        r#"{"type":"response.audio.delta","response_id":"r","delta":"BAU="}"#,
        r#"{"type":"response.audio.done","response_id":"r"}"#,
    ])
    .await
    .expect("events");
    let StreamEvent::MediaStart {
        index, kind, mime, ..
    } = &events[0]
    else {
        panic!("expected media start");
    };
    // Every audio event lands on the one index the adapter pinned the stream to.
    let audio_index = *index;
    assert_eq!(*kind, MediaKind::Audio);
    assert_eq!(mime.as_str(), "audio/pcm16");
    assert_eq!(
        events[1],
        StreamEvent::MediaChunk {
            index: audio_index,
            bytes: vec![1, 2, 3],
            last: false,
        }
    );
    assert_eq!(
        events[2],
        StreamEvent::MediaChunk {
            index: audio_index,
            bytes: vec![4, 5],
            last: false,
        }
    );
    let StreamEvent::MediaMetadata { index, metadata } = &events[3] else {
        panic!("expected media metadata");
    };
    assert_eq!(*index, audio_index);
    assert_eq!(metadata.transcript.as_deref(), Some("hello"));
    assert_eq!(
        events[4],
        StreamEvent::MediaChunk {
            index: audio_index,
            bytes: Vec::new(),
            last: true,
        }
    );
}

#[tokio::test]
async fn url_citation_annotations_become_citations() {
    let events = drain_partial(&[
        r#"{"type":"response.output_text.delta","output_index":0,"delta":"see "}"#,
        r#"{"type":"response.output_text.annotation.added","output_index":0,"content_index":0,"annotation_index":0,"annotation":{"type":"url_citation","url":"https://example.test","title":"Example","start_index":0,"end_index":3}}"#,
    ])
    .await.expect("events");
    let StreamEvent::Citation { index, citation } = &events[1] else {
        panic!("expected a citation");
    };
    assert_eq!(*index, 0);
    assert_eq!(
        citation.source,
        CitationSource::Url("https://example.test".to_owned())
    );
    assert_eq!(citation.title.as_deref(), Some("Example"));
}

#[tokio::test]
async fn file_citations_name_the_provider_file() {
    let events = drain_partial(&[
        r#"{"type":"response.output_text.annotation.added","output_index":0,"annotation":{"type":"file_citation","file_id":"file_1","filename":"notes.txt","index":0}}"#,
    ])
    .await.expect("events");
    let StreamEvent::Citation { citation, .. } = &events[0] else {
        panic!("expected a citation");
    };
    let CitationSource::ProviderFile { provider, file_id } = &citation.source else {
        panic!("expected a provider file source");
    };
    assert_eq!(provider.as_str(), "openai");
    assert_eq!(file_id, "file_1");
    assert_eq!(citation.title.as_deref(), Some("notes.txt"));
}

#[tokio::test]
async fn provider_tool_items_are_typed() {
    let events = drain_partial(&[
        r#"{"type":"response.output_item.done","output_index":0,"item":{"type":"web_search_call","id":"ws_1","status":"completed","action":{"type":"search","query":"rust"}}}"#,
        r#"{"type":"response.output_item.done","output_index":1,"item":{"type":"file_search_call","id":"fs_1","status":"completed","queries":["rust"],"results":[{"file_id":"f_1","text":"fast"}]}}"#,
    ])
    .await.expect("events");
    let StreamEvent::ProviderToolCall { tool, input, .. } = &events[1] else {
        panic!("expected a provider tool call, got {events:?}");
    };
    assert_eq!(tool.namespace, "openai");
    assert_eq!(tool.name, "web_search");
    assert_eq!(input["action"]["query"], "rust");
    let StreamEvent::ProviderToolResult { tool, output, .. } = &events[3] else {
        panic!("expected a provider tool result, got {events:?}");
    };
    assert_eq!(tool.name, "file_search");
    assert_eq!(output["results"][0]["text"], "fast");
}

#[tokio::test]
async fn host_executed_items_round_trip_as_extensions() {
    let events = drain_partial(&[
        r#"{"type":"response.output_item.done","output_index":0,"item":{"type":"custom_tool_call","call_id":"c_1","name":"run","input":"x"}}"#,
    ])
    .await.expect("events");
    let StreamEvent::Part {
        part: Part::Extension(extension),
        ..
    } = &events[0]
    else {
        panic!("expected an extension part");
    };
    assert_eq!(extension.namespace, "openai");
    assert_eq!(extension.data["type"], "custom_tool_call");
    assert_eq!(extension.data["input"], "x");
}

#[tokio::test]
async fn failures_and_unknown_events_are_handled() {
    let mut stream = decode(stream_of(&[
        r#"{"type":"keepalive"}"#,
        r#"{"type":"response.failed","response":{"error":{"code":"server_error","message":"boom"}}}"#,
    ]))
    .expect("decoder");
    let error = stream.next().await.expect("some").expect_err("error");
    assert_eq!(error.provider_kind(), Some(ProviderErrorKind::Other));

    let done = drain_partial(&["[DONE]", r#"{"type":"response.created"}"#])
        .await
        .expect("events");
    assert!(
        done.is_empty(),
        "the sentinel and the creation marker are dropped"
    );
}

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
