//! Native service descriptors; no model or credential is selected here.
use norte_core::{Result, operation::InferenceOperation as Op};
use norte_http::{
    Endpoint,
    vendor::{PresetAuth, PresetRoute as R, WirePreset},
};
const BATCH: &[R<'static>] = &[R::new(Endpoint::BatchJobs, "batch/jobs", Some(Op::Batch))];
/// The batch transport surface.
/// # Errors
/// Rejects an invalid built-in transport configuration.
pub fn batch_preset() -> Result<WirePreset<'static>> {
    surface("mistral.batch", BATCH)
}
const CLASSIFICATION: &[R<'static>] = &[
    R::new(
        Endpoint::Classification,
        "classifications",
        Some(Op::Classification),
    ),
    R::new(
        Endpoint::ChatClassification,
        "chat/classifications",
        Some(Op::Classification),
    ),
];
/// The classification transport surface.
/// # Errors
/// Rejects an invalid built-in transport configuration.
pub fn classification_preset() -> Result<WirePreset<'static>> {
    surface("mistral.classifications", CLASSIFICATION)
}
const CHAT_MODERATION: &[R<'static>] = &[R::new(
    Endpoint::ChatModeration,
    "chat/moderations",
    Some(Op::Moderation),
)];
/// The chat moderation transport surface.
/// # Errors
/// Rejects an invalid built-in transport configuration.
pub fn chat_moderation_preset() -> Result<WirePreset<'static>> {
    surface("mistral.chat-moderations", CHAT_MODERATION)
}
const TEXT_MODERATION: &[R<'static>] = &[R::new(
    Endpoint::Moderation,
    "moderations",
    Some(Op::Moderation),
)];
/// Text moderation reuses the compatible native verdicts decoder; this service omits category scores.
/// # Errors
/// Rejects an invalid built-in transport configuration.
pub fn text_moderation_preset() -> Result<WirePreset<'static>> {
    Ok(surface("openai.moderations", TEXT_MODERATION)?
        .with_quirk(norte_http::Quirk::ModerationCategoryVerdictsOnly))
}

fn surface(wire: &str, routes: &'static [R<'static>]) -> Result<WirePreset<'static>> {
    WirePreset::new(
        "mistral".parse()?,
        wire.parse()?,
        "https://api.mistral.ai/v1",
        routes,
    )?
    .with_authentication([PresetAuth::Bearer])
}
