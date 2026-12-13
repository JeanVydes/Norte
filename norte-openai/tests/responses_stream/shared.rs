//! The harness the stream cases share: a real adapter and the helpers that drive it.

pub(super) use futures_util::StreamExt;
pub(super) use norte_core::{
    ModelId, ModelRef, ProviderErrorKind, ProviderId, StreamEvent, WireFamily,
};
pub(super) use norte_http::{ServiceBinding, SseEvent, SseStream, VendorProfile};
pub(super) use norte_openai::{OpenAiContinuity, WIRE_RESPONSES};

pub(super) fn continuity() -> norte_core::Result<OpenAiContinuity> {
    let model = ModelRef::new(ProviderId::new("openai")?, ModelId::new("gpt-5")?);
    Ok(OpenAiContinuity::new(
        WireFamily::new(WIRE_RESPONSES)?,
        model,
    ))
}

/// Decodes one recorded event stream through a real adapter, the way a host
/// would once its transport has opened the stream.
pub(super) fn decode(sse: SseStream) -> norte_core::Result<norte_core::ModelStream> {
    let reference = ModelRef::new(ProviderId::new("openai")?, ModelId::new("gpt-5")?);
    let profile = VendorProfile::builder()
        .provider(reference.provider.clone())
        .wire(WireFamily::new(WIRE_RESPONSES)?)
        .base_url("https://api.openai.com/v1")
        .build()?;
    let adapter = norte_openai::responses::OpenAiResponses::new(
        ServiceBinding::builder(profile)
            .build()?
            .bind_reference(reference)?,
        norte_core::GenerationCapabilities::default(),
    )?;
    Ok(norte_http::GenerationWire::decode_stream(&adapter, sse))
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
