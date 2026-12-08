//! Shared model parameter and wire quirk types.

#![forbid(unsafe_code)]

mod endpoint;
mod generation_support;
/// Host-declared deviations from a wire protocol.
pub mod quirk;
mod supported_param;

pub use endpoint::{Endpoint, Endpoints, path_for};
pub use generation_support::{GenerationSupport, ParameterSupport};
pub use quirk::{
    FieldValue, MaxTokensField, Quirk, Quirks, ReasoningFormat, ReasoningReplay, StreamFraming,
    StreamTermination, StreamUsageMode, ThinkingControl, ToolArgumentsFormat,
};
pub use supported_param::SupportedParam;
