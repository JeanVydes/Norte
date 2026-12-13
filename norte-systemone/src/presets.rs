//! Native service descriptors; no model or credential is selected here.
use crate::WIRE_DECISIONS;
use norte_core::{Result, operation::InferenceOperation as Op};
use norte_http::{
    AuthRequirement, Endpoint,
    vendor::{PresetRoute as R, WirePreset},
};
const DECISION: &[R<'static>] = &[R::new(Endpoint::Decision, "systemone", Some(Op::Decision))];
fn hosted(provider: &str, base: &str) -> Result<WirePreset<'static>> {
    Ok(
        WirePreset::new(provider.parse()?, WIRE_DECISIONS.parse()?, base, DECISION)?
            .with_auth_requirement(AuthRequirement::Bearer),
    )
}
/// `SubQ` service surfaces.
pub mod subq {
    use super::{Result, WirePreset, hosted};

    /// Compatible `SubQ` decision service; it uses the shared decision codec.
    ///
    /// # Errors
    /// Rejects an invalid built-in transport configuration.
    pub fn decision() -> Result<WirePreset<'static>> {
        hosted("subq", "https://api.subq.ai/v1")
    }
}

/// The hosted `SystemOne` decision service.
///
/// # Errors
/// Rejects an invalid built-in transport configuration.
pub fn decision() -> Result<WirePreset<'static>> {
    hosted("systemone", "https://system-one.dev/v1")
}
