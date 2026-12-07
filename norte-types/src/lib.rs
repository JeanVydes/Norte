//! Shared model parameter and wire quirk types.

/// What a vendor profile reaches, as typed endpoints.
pub mod endpoint;
mod generation_support;
/// Host-declared deviations from a wire protocol.
pub mod quirk;
mod supported_param;

pub use endpoint::{Endpoint, Endpoints, path_for};
pub use generation_support::{GenerationSupport, ParameterSupport};
pub use quirk::{Quirk, Quirks};
pub use supported_param::SupportedParam;
