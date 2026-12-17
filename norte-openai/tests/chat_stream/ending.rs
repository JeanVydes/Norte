//! A decoded finish reason is provisional on wires that require a physical sentinel.
use super::shared::{decode_with, drain_with, stream_of};
use futures_util::{StreamExt, TryStreamExt, stream};
use norte_core::{Error, FinishReason, ProviderErrorKind, StreamEvent};
use norte_http::{Quirk, Quirks, StreamTermination};

const CALL: &str = r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","function":{"name":"lookup","arguments":"{}"}}]}}]}"#;
const FINISH: &str = r#"{"choices":[{"finish_reason":"tool_calls","delta":{}}]}"#;
const USAGE: &str = r#"{"choices":[],"usage":{"prompt_tokens":3,"completion_tokens":2}}"#;

fn strict() -> Quirks {
    [Quirk::StreamTermination(
        StreamTermination::SentinelRequired,
    )]
    .into_iter()
    .collect()
}

#[tokio::test]
async fn a_physical_sentinel_commits_the_native_reason_after_usage_and_closes_the_input() {
    // A read after the marker would fail instead of ending the stream. No socket EOF is needed.
    let input = stream_of(&[CALL, FINISH, USAGE, "[DONE]"])
        .chain(stream::once(async { Err(Error::Cancelled) }));
    let events: Vec<_> = decode_with(Box::pin(input), &strict())
        .expect("bound Chat adapter")
        .try_collect()
        .await
        .expect("physical sentinel");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, StreamEvent::ToolCallStart { name, .. } if name == "lookup"))
    );
    assert!(
        matches!(events.as_slice(), [.., StreamEvent::Usage(usage), StreamEvent::Finish(FinishReason::ToolCalls)] if usage.output_tokens == Some(2))
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, StreamEvent::Finish(_)))
            .count(),
        1
    );
}

#[tokio::test]
async fn the_wire_reason_is_preserved_and_unimplemented_termination_is_not_advertised() {
    let message = r#"{"choices":[{"delta":{"content":"final"},"finish_reason":"vendor_limit"}]}"#;
    let actual = drain_with(&[message, "[DONE]"], &strict())
        .await
        .expect("bound Chat adapter");
    assert!(
        matches!(actual.last(), Some(StreamEvent::Finish(FinishReason::Other(reason))) if reason == "vendor_limit")
    );
    let either = [Quirk::StreamTermination(
        StreamTermination::FinishEventOrSentinel,
    )]
    .into_iter()
    .collect();
    assert!(matches!(
        decode_with(stream_of(&[]), &either),
        Err(Error::InvalidInput(_))
    ));
}

#[tokio::test]
async fn truncation_or_a_lone_marker_never_reports_model_success() {
    for data in [&[FINISH, USAGE][..], &["[DONE]"][..]] {
        let events: Vec<_> = decode_with(stream_of(data), &strict())
            .expect("bound Chat adapter")
            .collect()
            .await;
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, Ok(StreamEvent::Finish(_))))
        );
        assert!(
            matches!(events.last(), Some(Err(error)) if error.provider_kind() == Some(ProviderErrorKind::Decode))
        );
    }
}

#[tokio::test]
async fn a_pending_reason_cannot_hide_a_transport_error_or_be_overwritten() {
    let stream = stream_of(&[FINISH]).chain(stream::once(async { Err(Error::Cancelled) }));
    let events: Vec<_> = decode_with(Box::pin(stream), &strict())
        .expect("bound Chat adapter")
        .collect()
        .await;
    assert!(matches!(events.as_slice(), [Err(Error::Cancelled)]));

    let second = r#"{"choices":[{"finish_reason":"stop","delta":{}}]}"#;
    for late in [second, CALL] {
        let events: Vec<_> = decode_with(stream_of(&[FINISH, late, "[DONE]"]), &strict())
            .expect("bound Chat adapter")
            .collect()
            .await;
        assert!(matches!(events.as_slice(), [Err(Error::Codec(_))]));
    }
}
