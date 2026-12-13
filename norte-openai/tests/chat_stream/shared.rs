//! The harness the stream cases share: a real adapter and helpers that drive it.

pub(super) use futures_util::StreamExt;
pub(super) use norte_core::{
    ModelId, ModelRef, ProviderErrorKind, ProviderId, StreamEvent, WireFamily,
};
pub(super) use norte_http::GenerationWire;
pub(super) use norte_http::{ServiceBinding, SseEvent, SseStream, VendorProfile};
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
    let mut builder = VendorProfile::builder()
        .provider(model()?.provider)
        .wire(WireFamily::new(WIRE_CHAT)?)
        .base_url("https://api.openai.com/v1");
    for quirk in quirks {
        builder = builder.quirk(quirk.clone());
    }
    let profile = builder.build()?;
    let adapter = OpenAiChat::new(
        ServiceBinding::builder(profile)
            .build()?
            .bind_reference(model()?)?,
        norte_core::GenerationCapabilities::default(),
    )?;
    Ok(adapter.decode_stream(sse))
}

/// The profile of the chat wire, with `quirks` declared.
pub(super) fn profile_with(
    quirks: &norte_http::Quirks,
) -> norte_core::Result<norte_http::VendorProfile> {
    let mut builder = VendorProfile::builder()
        .provider(ProviderId::new("openai")?)
        .wire(WireFamily::new(WIRE_CHAT)?)
        .base_url("https://api.openai.com/v1");
    for quirk in quirks {
        builder = builder.quirk(quirk.clone());
    }
    builder.build()
}

/// Folds decoded events the way the engine does, so a test sees exactly what a
/// host would keep.
///
/// Continuity is merged and attached as it arrives, not applied: it belongs to a
/// part, and the accumulator keeps it beside the part's content.
pub(super) fn accumulate(
    events: Vec<StreamEvent>,
) -> norte_core::Result<norte_core::stream::Accumulated> {
    let mut accumulator =
        norte_core::stream::StreamAccumulator::new(norte_core::model::StreamLimits::default());
    let continuity = continuity()?;
    let mut tokens: std::collections::BTreeMap<u32, norte_core::ContinuityToken> =
        std::collections::BTreeMap::new();
    for event in events {
        if let StreamEvent::Continuity { index, fragment } = &event {
            let merged = norte_core::ContinuityAdapter::merge(
                &continuity,
                tokens.get(index).cloned(),
                fragment.clone(),
            )?;
            tokens.insert(*index, merged.clone());
            accumulator.attach_continuity(*index, merged)?;
            continue;
        }
        accumulator.apply(event)?;
    }
    accumulator.finish()
}

/// The events of a stream decoded under `quirks`.
pub(super) async fn drain_with(
    data: &[&str],
    quirks: &norte_http::Quirks,
) -> norte_core::Result<Vec<StreamEvent>> {
    let mut stream = decode_with(stream_of(data), quirks)?;
    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        events.push(event?);
    }
    Ok(events)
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
