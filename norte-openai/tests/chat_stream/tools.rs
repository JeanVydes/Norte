//! Tool calls, media, citations, logprobs and errors.

use super::shared::*;
use futures_util::StreamExt;
use norte_core::{
    CitationSource, FinishReason, LogprobValue, MediaKind, ProviderErrorKind, StreamEvent,
};
use serde_json::Value;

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
async fn a_new_vendor_id_opens_a_second_call() {
    // The chunks carry no index, which only a wire that declares it can omit.
    let quirks: norte_http::Quirks = [norte_http::Quirk::ToolCallIndexOptional]
        .into_iter()
        .collect();
    let data = [
        r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"id":"call_A","function":{"name":"read","arguments":"{}"}}]},"finish_reason":null}]}"#,
        r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"id":"call_B","function":{"name":"edit","arguments":"{}"}}]},"finish_reason":null}]}"#,
        r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#,
    ];
    let mut stream = decode_with(stream_of(&data), &quirks).expect("adapter");
    let mut events = Vec::new();
    while let Some(event) = futures_util::StreamExt::next(&mut stream).await {
        events.push(event.expect("event"));
    }
    let names: Vec<&str> = events
        .iter()
        .filter_map(|event| match event {
            StreamEvent::ToolCallStart { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(names, vec!["read", "edit"], "two ids are two calls");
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
