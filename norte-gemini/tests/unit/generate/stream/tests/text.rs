//! Tests for the text, reasoning, usage and error decoding of a stream.

use super::super::*;
use super::fixtures::*;
use futures_util::StreamExt;
use norte_core::{LogprobValue, ProviderErrorKind, ReasoningVisibility};
use serde_json::json;

#[tokio::test]
async fn recorded_transcript_pins_the_critical_path() {
    let events = drain_fixture(include_str!("../../../../../fixtures/gemini.generate.json")).await;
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
async fn done_and_empty_chunks_are_ignored() {
    let events = drain_partial(&["[DONE]", r#"{"candidates":[]}"#]).await;
    assert!(events.is_empty(), "done and empty chunks yield no event");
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
