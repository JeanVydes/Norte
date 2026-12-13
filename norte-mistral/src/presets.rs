//! Inspectable presets for the native protocol surfaces.

use crate::{WIRE_BATCH, WIRE_CLASSIFICATION, WIRE_MODERATION};
use norte_core::{Result, operation::InferenceOperation as Op};
use norte_http::{
    AuthRequirement, Endpoint,
    vendor::{PresetResource, PresetRoute, WirePreset},
};

/// The batch surface for the public Mistral API.
///
/// # Errors
/// Returns an error if the built-in configuration is invalid.
pub fn batch() -> Result<WirePreset<'static>> {
    const ROUTES: &[PresetRoute<'static>] =
        &[
            PresetRoute::new(Endpoint::BatchJobs, "batch/jobs", Some(Op::Batch))
                .with_resources(&[PresetResource::ProviderFiles]),
        ];
    surface(WIRE_BATCH, ROUTES)
}

/// The classification surface for the public Mistral API.
///
/// # Errors
/// Returns an error if the built-in configuration is invalid.
pub fn classification() -> Result<WirePreset<'static>> {
    const ROUTES: &[PresetRoute<'static>] = &[
        PresetRoute::new(
            Endpoint::Classification,
            "classifications",
            Some(Op::Classification),
        ),
        PresetRoute::new(
            Endpoint::ChatClassification,
            "chat/classifications",
            Some(Op::Classification),
        ),
    ];
    surface(WIRE_CLASSIFICATION, ROUTES)
}

/// The moderation surface for the public Mistral API.
///
/// # Errors
/// Returns an error if the built-in configuration is invalid.
pub fn moderation() -> Result<WirePreset<'static>> {
    const ROUTES: &[PresetRoute<'static>] = &[PresetRoute::new(
        Endpoint::ChatModeration,
        "chat/moderations",
        Some(Op::Moderation),
    )];
    surface(WIRE_MODERATION, ROUTES)
}

fn surface(wire: &str, routes: &'static [PresetRoute<'static>]) -> Result<WirePreset<'static>> {
    Ok(WirePreset::new(
        "mistral".parse()?,
        wire.parse()?,
        "https://api.mistral.ai/v1",
        routes,
    )?
    .with_auth_requirement(AuthRequirement::Bearer))
}
