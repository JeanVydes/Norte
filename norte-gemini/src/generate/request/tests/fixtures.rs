//! Shared fixtures for the request-building tests.

use norte_core::{ModelId, ModelRef, ProviderId, WireFamily};

use crate::WIRE_GENERATE;
use crate::continuity::GeminiContinuity;

pub(super) fn model() -> ModelRef {
    ModelRef::new(
        ProviderId::new("google").expect("provider"),
        ModelId::new("gemini-2.5-pro").expect("model"),
    )
}

pub(super) fn continuity() -> GeminiContinuity {
    GeminiContinuity::new(WireFamily::new(WIRE_GENERATE).expect("family"), model())
}
