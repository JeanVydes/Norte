//! Scripted models that replay a fixed script.
//!
//! The continuity adapters live here, beside the models that use them, and the
//! models themselves are split by what they do: answer from a script, or fail
//! on purpose.

use std::sync::{Mutex, MutexGuard};

use norte_core::{
    ContinuityAdapter, ContinuityFragment, ContinuityScope, ContinuitySemantics, ContinuityToken,
    GenerationCapabilities, GenerationSupport, Modality, ModelRef, Part, Reasoning,
    ReasoningEffort, ReplayDecision, Result, StreamingGranularity, SupportedParam, ToolKind,
    WireFamily,
};
use serde_json::Value;

mod failing;
mod scripted;

pub use failing::FailingModel;
pub use scripted::ScriptedModel;

fn guard<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A [`ContinuityAdapter`] that just concatenates opaque bytes and replays
/// tokens with the default scope table. Enough to exercise the engine and the
/// accumulator without a vendor.
#[derive(Clone, Copy, Debug, Default)]
pub struct OpaqueContinuity;

#[async_trait::async_trait]
impl ContinuityAdapter for OpaqueContinuity {
    fn build(&self, wire: &Value) -> Result<ContinuityToken> {
        Ok(ContinuityToken::new(
            WireFamily::new("test.opaque")?,
            ContinuityScope::Any,
            1,
            serde_json::to_vec(wire)?,
        ))
    }

    fn merge(
        &self,
        base: Option<ContinuityToken>,
        fragment: ContinuityFragment,
    ) -> Result<ContinuityToken> {
        let mut payload = base
            .as_ref()
            .map(|token| token.payload().to_vec())
            .unwrap_or_default();
        match fragment.semantics {
            ContinuitySemantics::Append => payload.extend_from_slice(&fragment.bytes),
            _ => payload.clone_from(&fragment.bytes),
        }
        Ok(ContinuityToken::new(
            fragment.family,
            fragment.scope,
            fragment.schema_version,
            payload,
        ))
    }

    fn replay(
        &self,
        target: &ModelRef,
        _history: &[norte_core::Message],
        token: &ContinuityToken,
    ) -> ReplayDecision {
        ReplayDecision::default_for(target, token)
    }
}

/// A continuity adapter that replays only for its own exact model and, when a
/// tool result is still pending, refuses a cross-model replay with
/// [`ReplayDecision::Block`] instead of dropping the token (FR-CONT-2,
/// FR-CONT-4). Vendors whose reasoning/thought signatures must survive a tool
/// loop behave this way.
#[derive(Clone, Debug)]
pub struct StrictContinuity {
    model: ModelRef,
}

impl StrictContinuity {
    /// An adapter bound to `model`.
    #[must_use]
    pub fn new(model: ModelRef) -> Self {
        Self { model }
    }

    fn family() -> Result<WireFamily> {
        WireFamily::new("test.strict")
    }
}

#[async_trait::async_trait]
impl ContinuityAdapter for StrictContinuity {
    fn build(&self, wire: &Value) -> Result<ContinuityToken> {
        Ok(ContinuityToken::new(
            Self::family()?,
            ContinuityScope::Exact(self.model.clone()),
            1,
            serde_json::to_vec(wire)?,
        ))
    }

    fn merge(
        &self,
        base: Option<ContinuityToken>,
        fragment: ContinuityFragment,
    ) -> Result<ContinuityToken> {
        let mut payload = base
            .as_ref()
            .map(|token| token.payload().to_vec())
            .unwrap_or_default();
        match fragment.semantics {
            ContinuitySemantics::Append => payload.extend_from_slice(&fragment.bytes),
            _ => payload.clone_from(&fragment.bytes),
        }
        Ok(ContinuityToken::new(
            fragment.family,
            fragment.scope,
            fragment.schema_version,
            payload,
        ))
    }

    fn replay(
        &self,
        target: &ModelRef,
        history: &[norte_core::Message],
        token: &ContinuityToken,
    ) -> ReplayDecision {
        match ReplayDecision::default_for(target, token) {
            ReplayDecision::Replay => ReplayDecision::Replay,
            _ if history.iter().any(|message| {
                message
                    .parts
                    .iter()
                    .any(|part| matches!(part, Part::ToolResult(_)))
            }) =>
            {
                ReplayDecision::Block(
                    "strict continuity: cannot switch models mid tool loop".to_owned(),
                )
            }
            _ => ReplayDecision::Drop,
        }
    }
}

/// Text-only, function-tool, delta-streaming capabilities. The sensible
/// baseline for a scripted model.
///
/// # Panics
///
/// Panics only if these fixed baseline capability declarations become invalid.
#[must_use]
#[allow(
    clippy::expect_used,
    reason = "the fixed test capabilities are validated constants"
)]
pub fn text_capabilities() -> GenerationCapabilities {
    GenerationCapabilities::builder()
        .generation(
            GenerationSupport::builder()
                .supported(SupportedParam::MaxOutputTokens)
                .build(),
        )
        .input(Modality::Text)
        .output(Modality::Text)
        .streaming(StreamingGranularity::Delta)
        .tool_kind(ToolKind::Function)
        .reasoning(
            Reasoning::builder()
                .supported(true)
                .can_disable(true)
                .efforts([
                    ReasoningEffort::Minimal,
                    ReasoningEffort::Low,
                    ReasoningEffort::Medium,
                    ReasoningEffort::High,
                ])
                .supports_budget(true)
                .max_budget(32_000)
                .build()
                .expect("valid baseline reasoning support"),
        )
        .build()
        .expect("valid baseline generation capabilities")
}
