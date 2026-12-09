//! Credential-free transport metadata for this native wire.
use norte_core::{Result, operation::InferenceOperation as Op};
use norte_http::{
    Endpoint,
    vendor::{PresetAuth, PresetRoute as R, WirePreset},
};
const ROUTES: &[R<'static>] = &[
    R::new(
        Endpoint::AudioGeneration,
        "sound-generation",
        Some(Op::AudioGeneration),
    ),
    R::new(
        Endpoint::MusicGeneration,
        "music",
        Some(Op::MusicGeneration),
    ),
];
/// Inspect the service routes before injecting credentials.
/// # Errors
/// Rejects an invalid built-in transport configuration.
pub fn preset() -> Result<WirePreset<'static>> {
    WirePreset::new(
        "elevenlabs".parse()?,
        "elevenlabs.audio".parse()?,
        "https://api.elevenlabs.io/v1",
        ROUTES,
    )?
    .with_authentication([PresetAuth::Header("xi-api-key")])
}
