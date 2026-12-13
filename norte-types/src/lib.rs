//! Shared capability and execution vocabulary, wire quirks, plus the byte stream and
//! header types the HTTP transport and the provider-file port both use.

#![forbid(unsafe_code)]

mod authentication;
/// The byte stream shared by the transport and the file port.
pub mod body;
mod endpoint;
/// The error the shared types fail with.
pub mod error;
mod generation_support;
/// Case-insensitive HTTP headers that never print their values.
pub mod headers;
/// Host-declared deviations from a wire protocol.
pub mod quirk;
mod supported_param;

pub use authentication::AuthRequirement;
pub use body::{ByteStream, collect_with_limit};
pub use endpoint::{Endpoint, Endpoints, encode_path_segment, path_for};
pub use error::{Error, Result};
pub use generation_support::{GenerationSupport, GenerationSupportBuilder, ParameterSupport};
pub use headers::{HeaderName, Headers};
pub use quirk::{
    FieldValue, MaxTokensField, Quirk, Quirks, ReasoningFormat, ReasoningReplay, StreamFraming,
    StreamTermination, StreamUsageMode, ThinkingControl, ToolArgumentsFormat,
};
pub use supported_param::SupportedParam;

mod operation;
pub use operation::{
    ExecutionMode, InferenceOperation, JobAction, JobPhase, Modality, OperationTransport,
};
