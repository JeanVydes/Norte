//! The harness the stream cases share: a real adapter and helpers that drive it.

pub(super) use futures_util::StreamExt;
pub(super) use norte_core::{
    ModelId, ModelRef, ProviderErrorKind, ProviderId, StreamEvent, WireFamily,
};
pub(super) use norte_http::WireAdapter;
pub(super) use norte_http::{SseEvent, SseStream};
pub(super) use norte_openai::{OpenAiChat, OpenAiContinuity, WIRE_CHAT};

pub(super) fn continuity() -> norte_core::Result<OpenAiContinuity> {
    Ok(OpenAiContinuity::new(WireFamily::new(WIRE_CHAT)?, model()?))
}

pub(super) fn model() -> norte_core::Result<ModelRef> {
    Ok(ModelRef::new(
        ProviderId::new("openai")?,
        ModelId::new("gpt-4o")?,
    ))
}

/// Decodes one recorded event stream through a real adapter.
pub(super) fn decode(sse: SseStream) -> norte_core::Result<norte_core::ModelStream> {
    decode_with(sse, &norte_http::Quirks::new())
}

/// Decodes one recorded event stream through a real adapter whose profile
/// declares `quirks`.
pub(super) fn decode_with(
    sse: SseStream,
    quirks: &norte_http::Quirks,
) -> norte_core::Result<norte_core::ModelStream> {
    let profile = norte_http::VendorProfile::new(
        model()?.provider,
        WireFamily::new(WIRE_CHAT)?,
        "https://api.openai.com/v1",
    )?;
    let profile = quirks
        .iter()
        .cloned()
        .fold(profile, norte_http::VendorProfile::with_quirk);
    Ok(
        <OpenAiChat as WireAdapter>::new(model()?, profile, norte_core::Capabilities::default())?
            .decode_stream(sse),
    )
}

pub(super) fn stream_of(data: &[&str]) -> SseStream {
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

pub(super) async fn drain(data: &[&str]) -> norte_core::Result<Vec<StreamEvent>> {
    let mut stream = decode(stream_of(data))?;
    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        events.push(event?);
    }
    Ok(events)
}

pub(super) async fn drain_partial(data: &[&str]) -> norte_core::Result<Vec<StreamEvent>> {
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
pub(super) async fn drain_fixture(fixture: &str) -> norte_core::Result<Vec<StreamEvent>> {
    let data: Vec<String> = serde_json::from_str(fixture)?;
    let refs: Vec<&str> = data.iter().map(String::as_str).collect();
    drain(&refs).await
}
