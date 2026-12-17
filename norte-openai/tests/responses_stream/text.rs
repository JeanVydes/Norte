use super::shared::*;
use norte_core::{Error, FinishReason, Part, StreamAccumulator, StreamEvent, StreamLimits};
use serde_json::Value;

#[tokio::test]
async fn recorded_transcript_pins_the_critical_path() {
    let events = drain_fixture(include_str!("../../fixtures/openai.responses.json"))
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
async fn the_conversation_resource_id_is_surfaced() {
    let events = drain(&[
        r#"{"type":"response.created","response":{"id":"resp_1","conversation":{"id":"conv_1"},"status":"in_progress"}}"#,
        r#"{"type":"response.completed","response":{"id":"resp_1","conversation":{"id":"conv_1"},"status":"completed","usage":{}}}"#,
    ])
    .await
    .expect("events");
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::ResponseMetadata {
            provider_conversation_id: Some(id),
            ..
        } if id == "conv_1"
    )));
}

#[tokio::test]
async fn reports_the_model_from_the_responses_schema() {
    let events =
        drain(&[r#"{"type":"response.completed","response":{"model":"gpt-revision","usage":{}}}"#])
            .await
            .expect("events");
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::ResponseMetadata { resolved_model: Some(model), .. }
            if model == "gpt-revision"
    )));
    assert_eq!(
        events.last(),
        Some(&StreamEvent::Finish(FinishReason::Stop))
    );
}

#[tokio::test]
async fn incomplete_terminals_preserve_reason_metadata_and_usage() {
    for (terminal, expected) in [
        (
            r#"{"type":"response.incomplete","response":{"id":"resp_1","incomplete_details":{"reason":"max_output_tokens"},"usage":{"output_tokens":2}}}"#,
            FinishReason::Length,
        ),
        (
            r#"{"type":"response.incomplete","response":{"id":"resp_1","status":"incomplete","incomplete_details":{"reason":"content_filter"},"usage":{"output_tokens":2}}}"#,
            FinishReason::ContentFilter,
        ),
    ] {
        let events = drain(&[terminal]).await.expect("incomplete response");
        let [
            StreamEvent::ResponseMetadata {
                provider_response_id: Some(id),
                ..
            },
            StreamEvent::Usage(usage),
            StreamEvent::Finish(reason),
        ] = events.as_slice()
        else {
            panic!("expected metadata, usage and finish");
        };
        assert_eq!(id, "resp_1");
        assert_eq!(usage.output_tokens, Some(2));
        assert_eq!(reason, &expected);
    }
}

#[tokio::test]
async fn invalid_incomplete_terminals_leave_only_preceding_partial_text() {
    let incomplete_error = "openai wire: missing or unsupported Responses incomplete reason";
    let status_error = "openai wire: inconsistent Responses terminal status";
    for (terminal, diagnostic) in [
        (
            r#"{"type":"response.incomplete","response":{"id":"resp_1","usage":{"output_tokens":2}}}"#,
            incomplete_error,
        ),
        (
            r#"{"type":"response.incomplete","response":{"status":"incomplete","incomplete_details":{"reason":"unknown_reason"}}}"#,
            incomplete_error,
        ),
        (
            r#"{"type":"response.incomplete","response":{"status":"completed","incomplete_details":{"reason":"max_output_tokens"}}}"#,
            status_error,
        ),
        (
            r#"{"type":"response.completed","response":{"status":"incomplete","incomplete_details":{"reason":"content_filter"},"id":"resp_1","usage":{"output_tokens":2}}}"#,
            status_error,
        ),
    ] {
        let mut stream = decode(stream_of(&[
            r#"{"type":"response.output_text.delta","output_index":0,"delta":"partial"}"#,
            terminal,
        ]))
        .expect("decoder");
        let mut accumulator = StreamAccumulator::new(StreamLimits::default());
        let delta = stream.next().await.expect("delta").expect("text");
        accumulator.apply(delta).expect("fold text");
        assert!(matches!(
            stream.next().await,
            Some(Err(Error::Codec(message))) if message == diagnostic
        ));
        assert!(stream.next().await.is_none());
        let (recovered, failures) = accumulator.recover();
        assert!(failures.is_empty());
        assert!(recovered.finish_reason.is_none());
        assert!(matches!(recovered.parts.as_slice(), [Part::Text(part)] if part.text == "partial"));
    }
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
