//! The setup the cases share.

pub(super) use norte_core::{
    Message, ModelId, ModelRef, ModelRequest, ProviderId, ReasoningEffort, ToolKind, WireFamily,
};
pub(super) use norte_http::WireAdapter;
pub(super) use norte_http::{Quirk, Quirks, VendorProfile};
pub(super) use norte_openai::{OpenAiChat, OpenAiContinuity, WIRE_CHAT};
pub(super) use serde_json::Value;

pub(super) fn model() -> norte_core::Result<ModelRef> {
    Ok(ModelRef::new(
        ProviderId::new("openai")?,
        ModelId::new("gpt-4o")?,
    ))
}

pub(super) fn continuity() -> norte_core::Result<OpenAiContinuity> {
    Ok(OpenAiContinuity::new(WireFamily::new(WIRE_CHAT)?, model()?))
}

pub(super) fn profile() -> norte_core::Result<VendorProfile> {
    profile_with(&Quirks::new())
}

/// The same profile, with `quirks` declared.
pub(super) fn profile_with(quirks: &Quirks) -> norte_core::Result<VendorProfile> {
    let profile = VendorProfile::new(
        model()?.provider,
        WireFamily::new(WIRE_CHAT)?,
        "https://api.openai.com/v1",
    )?;
    Ok(quirks
        .iter()
        .cloned()
        .fold(profile, VendorProfile::with_quirk))
}

/// The capabilities the tests need: everything the mapping can write.
pub(super) fn capabilities() -> norte_core::Capabilities {
    norte_core::Capabilities::builder()
        .input(norte_core::Modality::Text)
        .input(norte_core::Modality::Image)
        .input(norte_core::Modality::Audio)
        .input(norte_core::Modality::Document)
        .output(norte_core::Modality::Text)
        .tool_kind(ToolKind::Function)
        .feature(norte_core::Feature::Logprobs)
        .feature(norte_core::Feature::ForcedToolChoice)
        .structured_output(norte_core::StructuredOutputMode::JsonSchema)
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

/// The body an adapter produces for `request` under `quirks`.
pub(super) fn build(
    _model: &ModelRef,
    _continuity: &OpenAiContinuity,
    quirks: &Quirks,
    request: &ModelRequest,
) -> norte_core::Result<Value> {
    <OpenAiChat as WireAdapter>::new(model()?, profile()?, capabilities())?
        .request_body_with_quirks(request, quirks)
}

#[test]
pub(super) fn instructions_map_to_the_system_role() {
    let request = ModelRequest::new(
        model().expect("model"),
        vec![Message::developer("be terse"), Message::user("hi")],
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect("build");
    assert_eq!(body["messages"][0]["role"], "system");
    assert_eq!(body["messages"][0]["content"], "be terse");
    assert_eq!(body["messages"][1]["role"], "user");
    assert_eq!(body["stream_options"]["include_usage"], true);
}

/// A quirks set with one quirk in it.
pub(super) fn only(quirk: Quirk) -> Quirks {
    [quirk].into_iter().collect()
}
