//! The harness the request cases share: a real adapter and the helpers that drive it.

pub(super) use norte_core::{
    ModelId, ModelRef, ModelRequest, ProviderId, ReasoningEffort, ToolKind, WireFamily,
};
pub(super) use norte_http::{Quirks, WireAdapter};
pub(super) use norte_openai::responses::OpenAiResponses;
pub(super) use norte_openai::{OpenAiContinuity, WIRE_RESPONSES};
pub(super) use serde_json::Value;

/// The body an adapter built for `model()` produces under `quirks`.
pub(super) fn quirked(quirks: &Quirks, request: &ModelRequest) -> norte_core::Result<Value> {
    <OpenAiResponses as WireAdapter>::new(model()?, profile(&model()?)?, text_capabilities())?
        .request_body_with_quirks(request, quirks)
}

/// The capabilities a Responses adapter is built with in these tests.
pub(super) fn text_capabilities() -> norte_core::Capabilities {
    norte_core::Capabilities::builder()
        .input(norte_core::Modality::Text)
        .output(norte_core::Modality::Text)
        // The tests exercise every thing the mapping can write: function and
        // provider tools, image/audio/video media, every effort level, logprobs.
        .tool_kind(ToolKind::Function)
        .tool_kind(ToolKind::ProviderExecuted)
        .input(norte_core::Modality::Image)
        .input(norte_core::Modality::Audio)
        .input(norte_core::Modality::Video)
        .input(norte_core::Modality::Document)
        .feature(norte_core::Feature::Logprobs)
        .feature(norte_core::Feature::ForcedToolChoice)
        .reasoning(norte_core::Reasoning {
            supported: true,
            can_disable: true,
            efforts: [
                ReasoningEffort::Minimal,
                ReasoningEffort::Low,
                ReasoningEffort::Medium,
                ReasoningEffort::High,
                ReasoningEffort::XHigh,
                ReasoningEffort::Max,
            ]
            .into_iter()
            .collect(),
            supports_budget: true,
            max_budget: None,
        })
        .build()
}

/// The vendor profile a Responses adapter is built with in these tests.
pub(super) fn profile(model: &ModelRef) -> norte_core::Result<norte_http::VendorProfile> {
    norte_http::VendorProfile::new(
        model.provider.clone(),
        WireFamily::new(WIRE_RESPONSES)?,
        "https://api.openai.com/v1",
    )
}

/// Builds the wire body for one Responses request with no quirks: an adapter
/// whose profile declares none.
pub(super) fn build(
    model: &ModelRef,
    continuity: &OpenAiContinuity,
    request: &ModelRequest,
) -> norte_core::Result<Value> {
    let _ = continuity;
    let adapter =
        <OpenAiResponses as WireAdapter>::new(model.clone(), profile(model)?, text_capabilities())?;
    adapter.request_body(request)
}

pub(super) fn model() -> norte_core::Result<ModelRef> {
    Ok(ModelRef::new(
        ProviderId::new("openai")?,
        ModelId::new("gpt-5")?,
    ))
}

pub(super) fn continuity() -> norte_core::Result<OpenAiContinuity> {
    Ok(OpenAiContinuity::new(
        WireFamily::new(WIRE_RESPONSES)?,
        model()?,
    ))
}
