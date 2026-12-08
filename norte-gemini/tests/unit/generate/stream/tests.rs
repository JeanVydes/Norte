use super::*;
use futures_util::StreamExt;
use norte_core::{ContinuityAdapter, ModelId, ModelRef, ProviderId, WireFamily};
use norte_http::SseEvent;

use crate::WIRE_GENERATE;

fn continuity() -> GeminiContinuity {
    let model = ModelRef::new(
        ProviderId::new("google").expect("provider"),
        ModelId::new("gemini-2.5-pro").expect("model"),
    );
    GeminiContinuity::new(WireFamily::new(WIRE_GENERATE).expect("family"), model)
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

async fn drain_quirks(data: &[&str], quirks: &norte_http::Quirks) -> Vec<StreamEvent> {
    let mut stream = map(stream_of(data), continuity(), quirks);
    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        events.push(event.expect("event"));
    }
    events
}

fn decode_continuity(events: &[StreamEvent]) -> Value {
    let fragment = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::Continuity { fragment, .. } => Some(fragment.clone()),
            _ => None,
        })
        .expect("continuity");
    let token = continuity().merge(None, fragment).expect("merge");
    continuity().decode(&token).expect("decode")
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
    let events = drain_fixture(include_str!("../../../../fixtures/gemini.generate.json")).await;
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
    assert_eq!(usage.input_tokens, Some(7));
    assert_eq!(usage.output_tokens, Some(2));
    assert_eq!(usage.cache_read_tokens, Some(3));
    assert_eq!(
        events.last(),
        Some(&StreamEvent::Finish(FinishReason::Stop))
    );
}

#[tokio::test]
async fn reports_the_model_version_from_the_generate_schema() {
    let events = drain(&[
        r#"{"modelVersion":"gemini-revision","candidates":[{"content":{"parts":[{"text":"ok"}]},"finishReason":"STOP"}]}"#,
    ])
    .await;
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::ResponseMetadata { resolved_model: Some(model), .. }
            if model == "gemini-revision"
    )));
}

#[tokio::test]
async fn a_renamed_usage_counter_is_claimed_under_its_neutral_name() {
    let aliases = [("promptTokenCount".to_owned(), "input_tokens".to_owned())]
        .into_iter()
        .collect();
    let quirks: norte_http::Quirks = [norte_http::Quirk::UsageFieldAliases { fields: aliases }]
        .into_iter()
        .collect();
    let events = drain_quirks(
        &[r#"{"candidates":[{"content":{"role":"model","parts":[{"text":"hi"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":7}}"#],
        &quirks,
    )
    .await;
    let usage = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::Usage(usage) => Some(usage),
            _ => None,
        })
        .expect("usage");
    assert_eq!(usage.input_tokens, Some(7));
    assert!(!usage.vendor.contains_key("promptTokenCount"));
}

#[tokio::test]
async fn text_deltas_and_usage_survive_the_decode() {
    let events = drain(&[
        r#"{"candidates":[{"content":{"role":"model","parts":[{"text":"Hel"}]}}]}"#,
        r#"{"candidates":[{"content":{"role":"model","parts":[{"text":"lo"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":7,"candidatesTokenCount":2,"cachedContentTokenCount":3,"totalTokenCount":9,"toolUsePromptTokenCount":1,"promptTokensDetails":[{"modality":"TEXT","tokenCount":7}]}}"#,
    ])
    .await;
    assert_eq!(
        events[0],
        StreamEvent::TextDelta {
            index: 0,
            text: "Hel".to_owned(),
        }
    );
    assert_eq!(
        events[1],
        StreamEvent::TextDelta {
            index: 0,
            text: "lo".to_owned(),
        }
    );
    let StreamEvent::Usage(usage) = &events[2] else {
        panic!("expected usage");
    };
    assert_eq!(usage.input_tokens, Some(7));
    assert_eq!(usage.output_tokens, Some(2));
    assert_eq!(usage.cache_read_tokens, Some(3));
    // Gemini breaks tokens down by modality and counts tool prompts: the
    // neutral vocabulary names none of it, so it survives verbatim.
    assert_eq!(
        usage.vendor.get("totalTokenCount").and_then(Value::as_u64),
        Some(9)
    );
    assert_eq!(
        usage
            .vendor
            .get("toolUsePromptTokenCount")
            .and_then(Value::as_u64),
        Some(1)
    );
    assert_eq!(
        usage
            .vendor
            .get("promptTokensDetails")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(1)
    );
    assert_eq!(events[3], StreamEvent::Finish(FinishReason::Stop));
}

#[tokio::test]
async fn function_calls_keep_their_signature() {
    let events = drain(&[
        r#"{"candidates":[{"content":{"role":"model","parts":[{"functionCall":{"name":"lookup","args":{"q":1}},"thoughtSignature":"sig"}]},"finishReason":"STOP"}]}"#,
    ])
    .await;
    let StreamEvent::ToolCallStart { index, name, .. } = &events[0] else {
        panic!("expected tool call start");
    };
    assert_eq!(*index, 0);
    assert_eq!(name, "lookup");
    let args = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::ToolCallDelta { arguments, .. } => Some(arguments.clone()),
            _ => None,
        })
        .expect("arguments");
    assert_eq!(args, r#"{"q":1}"#);
    let decoded = decode_continuity(&events);
    assert_eq!(decoded["functionCall"]["name"], "lookup");
    assert_eq!(decoded["thoughtSignature"], "sig");
    assert_eq!(
        events.last(),
        Some(&StreamEvent::Finish(FinishReason::ToolCalls))
    );
}

#[tokio::test]
async fn thought_summaries_stream_then_settle_with_continuity() {
    let events = drain(&[
        r#"{"candidates":[{"content":{"role":"model","parts":[{"text":"plan","thought":true}]}}]}"#,
        r#"{"candidates":[{"content":{"role":"model","parts":[{"text":"the answer","thoughtSignature":"sig"}]},"finishReason":"STOP"}]}"#,
    ])
    .await;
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
            text: "plan".to_owned(),
        }
    );
    assert_eq!(
        events[2],
        StreamEvent::TextDelta {
            index: 1,
            text: "the answer".to_owned(),
        }
    );
    assert!(matches!(
        &events[3],
        StreamEvent::Continuity { index: 1, .. }
    ));
}

#[tokio::test]
async fn text_signature_is_stored_with_the_whole_text() {
    let events = drain_partial(&[
        r#"{"candidates":[{"content":{"parts":[{"text":"an "}]}}]}"#,
        r#"{"candidates":[{"content":{"parts":[{"text":"answer","thoughtSignature":"sig"}]}}]}"#,
    ])
    .await;
    let decoded = decode_continuity(&events);
    assert_eq!(decoded["text"], "an answer");
    assert_eq!(decoded["thoughtSignature"], "sig");
}

#[tokio::test]
async fn inline_media_is_materialized() {
    let events = drain_partial(&[
        r#"{"candidates":[{"content":{"parts":[{"inlineData":{"mimeType":"image/png","data":"AQID"}}]}}]}"#,
    ])
    .await;
    let StreamEvent::MediaStart {
        index, kind, mime, ..
    } = &events[0]
    else {
        panic!("expected media start");
    };
    assert_eq!(*index, 0);
    assert_eq!(*kind, MediaKind::Image);
    assert_eq!(mime.as_str(), "image/png");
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
async fn audio_output_is_materialized_as_audio() {
    let events = drain_partial(&[
        r#"{"candidates":[{"content":{"parts":[{"inlineData":{"mimeType":"audio/wav","data":"AQID"}}]}}]}"#,
    ])
    .await;
    let StreamEvent::MediaStart { kind, mime, .. } = &events[0] else {
        panic!("expected media start");
    };
    assert_eq!(*kind, MediaKind::Audio);
    assert_eq!(mime.as_str(), "audio/wav");
}

#[tokio::test]
async fn video_output_is_materialized_as_video() {
    let events = drain_partial(&[
        r#"{"candidates":[{"content":{"parts":[{"fileData":{"mimeType":"video/mp4","fileUri":"https://example.test/a.mp4"}}]}}]}"#,
    ])
    .await;
    let StreamEvent::Part {
        part: Part::Media(media),
        ..
    } = &events[0]
    else {
        panic!("expected media part");
    };
    assert_eq!(media.kind, MediaKind::Video);
}

#[tokio::test]
async fn vendor_file_output_is_a_url_for_the_engine_to_ingest() {
    let events = drain_partial(&[
        r#"{"candidates":[{"content":{"parts":[{"fileData":{"mimeType":"image/jpeg","fileUri":"https://example.test/a.jpg"}}]}}]}"#,
    ])
    .await;
    let StreamEvent::Part {
        index,
        part: Part::Media(media),
    } = &events[0]
    else {
        panic!("expected media part");
    };
    assert_eq!(*index, 0);
    assert_eq!(media.kind, MediaKind::Image);
    assert_eq!(
        media.source,
        MediaSource::Url("https://example.test/a.jpg".to_owned())
    );
}

#[tokio::test]
async fn code_execution_parts_become_typed_provider_parts() {
    let events = drain_partial(&[
        r#"{"candidates":[{"content":{"parts":[{"executableCode":{"language":"PYTHON","code":"1+1"}}]}}]}"#,
        r#"{"candidates":[{"content":{"parts":[{"codeExecutionResult":{"outcome":"OUTCOME_OK","output":"2"}}]}}]}"#,
    ])
    .await;
    let StreamEvent::ProviderToolCall {
        call_id,
        tool,
        input,
        ..
    } = &events[1]
    else {
        panic!("expected a provider tool call, got {events:?}");
    };
    assert_eq!(tool.namespace, "google");
    assert_eq!(tool.name, "code_execution");
    assert_eq!(input["code"], "1+1");
    let StreamEvent::ProviderToolResult {
        call_id: result_id,
        output,
        ..
    } = &events[3]
    else {
        panic!("expected a provider tool result, got {events:?}");
    };
    assert_eq!(result_id, call_id);
    assert_eq!(output["outcome"], "OUTCOME_OK");
    assert_eq!(output["output"], "2");
}

#[tokio::test]
async fn unknown_parts_round_trip_as_extensions() {
    let events = drain_partial(&[
        r#"{"candidates":[{"content":{"parts":[{"vendorExtension":{"payload":[1,2,3]}}]}}]}"#,
    ])
    .await;
    let StreamEvent::Part {
        part: Part::Extension(extension),
        ..
    } = &events[0]
    else {
        panic!("expected extension part");
    };
    assert_eq!(extension.namespace, "google");
    assert_eq!(
        extension.data["vendorExtension"]["payload"],
        json!([1, 2, 3])
    );
}

#[tokio::test]
async fn empty_parts_are_ignored() {
    let events = drain_partial(&[r#"{"candidates":[{"content":{"parts":[{}]}}]}"#]).await;
    assert!(events.is_empty(), "an empty part yields no event");
}

#[tokio::test]
async fn blocked_prompts_finish_as_content_filter() {
    let events = drain(&[r#"{"promptFeedback":{"blockReason":"SAFETY"}}"#]).await;
    assert_eq!(
        events,
        vec![StreamEvent::Finish(FinishReason::ContentFilter)]
    );
}

#[tokio::test]
async fn stream_errors_are_classified() {
    let mut stream = map(
        stream_of(&[
            r#"{"error":{"code":429,"message":"quota","status":"RESOURCE_EXHAUSTED","details":[{"@type":"type.googleapis.com/google.rpc.RetryInfo","retryDelay":"19.104108766s"}]}}"#,
        ]),
        continuity(),
        &norte_http::Quirks::new(),
    );
    let error = stream.next().await.expect("some").expect_err("error");
    assert_eq!(error.provider_kind(), Some(ProviderErrorKind::RateLimited));
    assert_eq!(
        error.retry_after(),
        Some(std::time::Duration::from_secs_f64(19.104_108_766))
    );
}

#[tokio::test]
async fn grounding_metadata_becomes_url_citations() {
    let events = drain(&[
        r#"{"candidates":[{"content":{"parts":[{"text":"Rust is fast"}]},"groundingMetadata":{"groundingChunks":[{"web":{"uri":"https://example.test/rust","title":"Rust"}}],"groundingSupports":[{"segment":{"startIndex":0,"endIndex":4},"groundingChunkIndices":[0]}]},"finishReason":"STOP"}]}"#,
    ])
    .await;
    let StreamEvent::Citation { index, citation } = &events[1] else {
        panic!("expected a citation");
    };
    assert_eq!(*index, 0);
    assert_eq!(
        citation.source,
        CitationSource::Url("https://example.test/rust".to_owned())
    );
    assert_eq!(citation.title.as_deref(), Some("Rust"));
}

#[tokio::test]
async fn video_metadata_is_carried_on_the_media_part() {
    let events = drain_partial(&[
        r#"{"candidates":[{"content":{"parts":[{"fileData":{"mimeType":"video/mp4","fileUri":"https://example.test/a.mp4"},"videoMetadata":{"startOffset":"1s","endOffset":"10s","fps":5}}]}}]}"#,
    ])
    .await;
    let StreamEvent::Part {
        part: Part::Media(media),
        ..
    } = &events[0]
    else {
        panic!("expected media part");
    };
    assert_eq!(media.kind, MediaKind::Video);
    assert_eq!(
        media.metadata.extension["google.video_metadata"],
        json!({"startOffset": "1s", "endOffset": "10s", "fps": 5})
    );
}

#[tokio::test]
async fn citation_metadata_sources_become_citations() {
    let events = drain_partial(&[
        r#"{"candidates":[{"content":{"parts":[{"text":"Rust"}]},"citationMetadata":{"citationSources":[{"uri":"https://example.test/a","title":"A"},{"uri":"https://example.test/b","title":"B","startIndex":0,"endIndex":4,"license":"CC"}]}}]}"#,
    ])
    .await;
    let StreamEvent::Citation { citation, .. } = &events[1] else {
        panic!("expected a citation");
    };
    assert_eq!(
        citation.source,
        CitationSource::Url("https://example.test/a".to_owned())
    );
    assert_eq!(citation.title.as_deref(), Some("A"));
    let StreamEvent::Citation { citation, .. } = &events[2] else {
        panic!("expected a citation");
    };
    assert_eq!(
        citation.source,
        CitationSource::Extension {
            namespace: "google".to_owned(),
            data: json!({
                "uri": "https://example.test/b",
                "title": "B",
                "startIndex": 0,
                "endIndex": 4,
                "license": "CC",
            }),
        }
    );
    assert_eq!(citation.title.as_deref(), Some("B"));
}

#[tokio::test]
async fn safety_ratings_are_surfaced_verbatim() {
    let events = drain_partial(&[
        r#"{"candidates":[{"content":{"parts":[{"text":"hi"}]},"safetyRatings":[{"category":"HARM_CATEGORY_HATE_SPEECH","probability":"NEGLIGIBLE","probabilityScore":0.1,"blocked":false}]}]}"#,
    ])
    .await;
    let StreamEvent::SafetyRatings { ratings } = &events[1] else {
        panic!("expected safety ratings, got {events:?}");
    };
    assert_eq!(ratings[0].category, "HARM_CATEGORY_HATE_SPEECH");
    assert_eq!(ratings[0].probability.as_deref(), Some("NEGLIGIBLE"));
    assert!(!ratings[0].blocked);
    assert_eq!(ratings[0].extension["probabilityScore"], json!(0.1));
}

#[tokio::test]
async fn grounding_attributions_become_citations() {
    let events = drain_partial(&[
        r#"{"candidates":[{"content":{"parts":[{"text":"Rust"}]},"groundingAttributions":[{"sourceId":{"groundingChunk":{"web":{"uri":"https://example.test/a","title":"A"}}},"content":{"parts":[{"text":"Rust"}]}}]}]}"#,
    ])
    .await;
    let StreamEvent::Citation { citation, .. } = &events[1] else {
        panic!("expected a citation, got {events:?}");
    };
    assert_eq!(
        citation.source,
        CitationSource::Url("https://example.test/a".to_owned())
    );
    assert_eq!(citation.title.as_deref(), Some("A"));
}

#[tokio::test]
async fn done_and_empty_chunks_are_ignored() {
    let events = drain_partial(&["[DONE]", r#"{"candidates":[]}"#]).await;
    assert!(events.is_empty(), "done and empty chunks yield no event");
}

#[tokio::test]
async fn logprobs_decode_against_the_streamed_text_part() {
    let events = drain_partial(&[
        r#"{"candidates":[{"content":{"parts":[{"text":"Hello"}]},"logprobsResult":{"chosenCandidates":[{"token":"Hello","tokenId":123,"logProbability":-0.4},{"token":" world","logProbability":-0.2}],"topCandidates":[{"candidates":[{"token":"Hello","logProbability":-0.4},{"token":"Hi","logProbability":-1.9}]},{"candidates":[{"token":" world","logProbability":-0.2}]}],"logProbabilitySum":-0.6},"avgLogprobs":-0.3}]}"#,
    ])
    .await;

    let text = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::TextDelta { index, text } => Some((*index, text.as_str())),
            _ => None,
        })
        .expect("text delta");

    let entries = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::Logprobs { index, entries } if *index == text.0 => Some(entries),
            _ => None,
        })
        .expect("logprobs");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].token, "Hello");
    assert_eq!(entries[0].logprob, LogprobValue::new(-0.4));
    assert_eq!(entries[0].alternatives.len(), 2);
    assert_eq!(entries[0].alternatives[1].token, "Hi");
    assert_eq!(
        entries[0].extension.get("tokenId"),
        Some(&json!(123)),
        "unmodelled vendor fields survive"
    );
}
