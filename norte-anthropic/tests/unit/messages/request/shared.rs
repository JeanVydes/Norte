//! The setup every request-builder test uses.
//!
//! Everything a case may need is re-exported here, so each test file starts
//! with a single `use super::shared::*;`.

pub(super) use super::super::*;
pub(super) use norte_core::{
    CallId, Capabilities, ContinuityAdapter, ExtensionPart, MimeType, ModelId, ProviderId,
    ProviderTool, ProviderToolCallPart, ProviderToolResultPart, Reasoning, ReasoningPart,
    ReasoningVisibility, ToolCallPart, ToolChoice, ToolName, WireFamily,
};
pub(super) use serde_json::json;

use crate::WIRE_MESSAGES;

pub(super) fn model() -> ModelRef {
    ModelRef::new(
        ProviderId::new("anthropic").expect("provider"),
        ModelId::new("claude-sonnet-4").expect("model"),
    )
}

pub(super) fn model_named(id: &str) -> ModelRef {
    ModelRef::new(
        ProviderId::new("anthropic").expect("provider"),
        ModelId::new(id).expect("model"),
    )
}

pub(super) fn continuity() -> AnthropicContinuity {
    AnthropicContinuity::new(WireFamily::new(WIRE_MESSAGES).expect("family"), model())
}

pub(super) fn continuity_for(model: &ModelRef) -> AnthropicContinuity {
    AnthropicContinuity::new(
        WireFamily::new(WIRE_MESSAGES).expect("family"),
        model.clone(),
    )
}

pub(super) fn test_capabilities() -> Capabilities {
    Capabilities::builder()
        .reasoning(Reasoning {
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

pub(super) fn build(
    model: &ModelRef,
    continuity: &AnthropicContinuity,
    request: &ModelRequest,
) -> Result<Value> {
    super::super::build(model, continuity, &test_capabilities(), request)
}

pub(super) fn build_count(
    model: &ModelRef,
    continuity: &AnthropicContinuity,
    request: &ModelRequest,
) -> Result<Value> {
    super::super::build_count(model, continuity, &test_capabilities(), request)
}

pub(super) fn build_for(id: &str, request: &ModelRequest) -> Result<Value> {
    let model = model_named(id);
    let continuity = continuity_for(&model);
    super::super::build(&model, &continuity, &test_capabilities(), request)
}

pub(super) fn build_for_with(
    id: &str,
    capabilities: &Capabilities,
    request: &ModelRequest,
) -> Result<Value> {
    let model = model_named(id);
    let continuity = continuity_for(&model);
    super::super::build(&model, &continuity, capabilities, request)
}
