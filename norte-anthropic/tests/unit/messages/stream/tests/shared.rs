//! The setup every stream test uses.

pub(super) use super::super::*;
pub(super) use crate::continuity::AnthropicContinuity;
pub(super) use crate::messages::stream::values::finish_reason;
pub(super) use futures_util::StreamExt;
pub(super) use norte_core::Result;
pub(super) use norte_core::{
    CitationSource, ContinuityAdapter, FinishReason, ModelId, ModelRef, Part, ProviderErrorKind,
    ProviderId, ReasoningVisibility, StreamEvent, WireFamily,
};
use norte_http::{SseEvent, SseStream};
pub(super) use serde_json::Value;

use crate::WIRE_MESSAGES;

pub(super) fn continuity() -> AnthropicContinuity {
    let model = ModelRef::new(
        ProviderId::new("anthropic").expect("provider"),
        ModelId::new("claude-sonnet-4").expect("model"),
    );
    AnthropicContinuity::new(WireFamily::new(WIRE_MESSAGES).expect("family"), model)
}

pub(super) fn stream_of(data: &[&str]) -> SseStream {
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

pub(super) async fn drain(data: &[&str]) -> Vec<StreamEvent> {
    let mut stream = map(stream_of(data), continuity(), &norte_http::Quirks::new());
    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        events.push(event.expect("event"));
    }
    events
}

pub(super) async fn drain_partial(data: &[&str]) -> Vec<StreamEvent> {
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
pub(super) async fn drain_fixture(fixture: &str) -> Vec<StreamEvent> {
    let data: Vec<String> = serde_json::from_str(fixture).expect("fixture json");
    let refs: Vec<&str> = data.iter().map(String::as_str).collect();
    drain(&refs).await
}
