//! Shared fixtures for the stream decoding tests.

use super::super::*;
use crate::continuity::GeminiContinuity;
use futures_util::StreamExt;
use norte_core::{
    ContinuityAdapter, ModelId, ModelRef, ProviderErrorKind, ProviderId, StreamEvent, WireFamily,
};
use norte_http::SseEvent;
use serde_json::Value;

use crate::WIRE_GENERATE;

pub(super) fn continuity() -> GeminiContinuity {
    let model = ModelRef::new(
        ProviderId::new("google").expect("provider"),
        ModelId::new("gemini-2.5-pro").expect("model"),
    );
    GeminiContinuity::new(WireFamily::new(WIRE_GENERATE).expect("family"), model)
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

pub(super) async fn drain_quirks(data: &[&str], quirks: &norte_http::Quirks) -> Vec<StreamEvent> {
    let mut stream = map(stream_of(data), continuity(), quirks);
    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        events.push(event.expect("event"));
    }
    events
}

pub(super) fn decode_continuity(events: &[StreamEvent]) -> Value {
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
