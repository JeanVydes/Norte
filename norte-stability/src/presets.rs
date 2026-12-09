//! Credential-free transport metadata for this native wire.
use norte_core::{Result, operation::InferenceOperation as Op};
use norte_http::{
    Endpoint,
    vendor::{PresetAuth, PresetRoute as R, WirePreset},
};
const ROUTES: &[R<'static>] = &[
    R::new(
        Endpoint::ImageGeneration,
        "stable-image/generate/core",
        Some(Op::ImageGeneration),
    ),
    R::new(
        Endpoint::ImageEditing,
        "stable-image/edit/inpaint",
        Some(Op::ImageEditing),
    ),
];
/// Inspect the service routes before injecting credentials.
/// # Errors
/// Rejects an invalid built-in transport configuration.
pub fn preset() -> Result<WirePreset<'static>> {
    WirePreset::new(
        "stability".parse()?,
        "stability.image".parse()?,
        "https://api.stability.ai/v2beta",
        ROUTES,
    )?
    .with_authentication([PresetAuth::Bearer])
}
