//! Native service descriptors; no model or credential is selected here.
use norte_core::{Result, operation::InferenceOperation as Op};
use norte_http::{
    AuthRequirement, Endpoint,
    vendor::{PresetRoute as R, WirePreset},
};
const DECISION: &[R<'static>] = &[R::new(Endpoint::Decision, "systemone", Some(Op::Decision))];
fn hosted(provider: &str, base: &str) -> Result<WirePreset<'static>> {
    Ok(WirePreset::new(
        provider.parse()?,
        "systemone.decisions".parse()?,
        base,
        DECISION,
    )?
    .with_auth_requirement(AuthRequirement::Bearer))
}
/// Compatible `SubQ` deployment; the decision codec and route are shared.
/// # Errors
/// Rejects an invalid built-in transport configuration.
pub fn subq_preset() -> Result<WirePreset<'static>> {
    hosted("subq", "https://api.subq.ai/v1")
}
/// The decision transport surface.
/// # Errors
/// Rejects an invalid built-in transport configuration.
pub fn decision_preset() -> Result<WirePreset<'static>> {
    hosted("systemone", "https://system-one.dev/v1")
}
