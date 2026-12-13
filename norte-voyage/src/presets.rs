//! Inspectable presets for the native protocol surfaces.

use crate::{WIRE_BATCH, WIRE_RERANK};
use norte_core::{Result, operation::InferenceOperation as Op};
use norte_http::{
    AuthRequirement, Endpoint,
    vendor::{PresetResource, PresetRoute, WirePreset},
};

/// The batch surface for the public Voyage API.
///
/// # Errors
/// Returns an error if the built-in configuration is invalid.
pub fn batch() -> Result<WirePreset<'static>> {
    const ROUTES: &[PresetRoute<'static>] =
        &[
            PresetRoute::new(Endpoint::BatchJobs, "batches", Some(Op::Batch))
                .with_resources(&[PresetResource::ProviderFiles]),
        ];
    surface(WIRE_BATCH, ROUTES)
}

/// The rerank surface for the public Voyage API.
///
/// # Errors
/// Returns an error if the built-in configuration is invalid.
pub fn rerank() -> Result<WirePreset<'static>> {
    const ROUTES: &[PresetRoute<'static>] = &[PresetRoute::new(
        Endpoint::Rerank,
        "rerank",
        Some(Op::Rerank),
    )];
    surface(WIRE_RERANK, ROUTES)
}

fn surface(wire: &str, routes: &'static [PresetRoute<'static>]) -> Result<WirePreset<'static>> {
    Ok(WirePreset::new(
        "voyage".parse()?,
        wire.parse()?,
        "https://api.voyageai.com/v1",
        routes,
    )?
    .with_auth_requirement(AuthRequirement::Bearer))
}
