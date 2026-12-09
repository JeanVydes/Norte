//! Unlike Developer REST, Gemini Live uses an origin without a version prefix.
//! Vertex video uses the host's project/location and Cloud OAuth, not a Developer key.
use super::{Endpoint, GOOGLE_PROVIDER, Op, PresetAuth, R, Result, WirePreset};

const LIVE: &[R<'static>] = &[R::new(
    Endpoint::Realtime,
    "ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent",
    Some(Op::Realtime),
)];
const VIDEO: &[R<'static>] = &[
    R::new(
        Endpoint::VideoGeneration,
        "models/{model}:predictLongRunning",
        Some(Op::VideoGeneration),
    )
    .with_additional_operations(&[Op::VideoEditing]),
    R::new(
        Endpoint::VideoOperation,
        "models/{model}:fetchPredictOperation",
        Some(Op::VideoGeneration),
    )
    .with_additional_operations(&[Op::VideoEditing]),
];
/// The [Live WebSocket handshake](https://ai.google.dev/gemini-api/docs/live-api/get-started-websocket).
/// The socket transport upgrades the bound HTTPS origin to WSS.
/// # Errors
/// Rejects an invalid built-in configuration.
pub fn gemini_live_preset() -> Result<WirePreset<'static>> {
    WirePreset::new(
        GOOGLE_PROVIDER.parse()?,
        "google.live".parse()?,
        "https://generativelanguage.googleapis.com",
        LIVE,
    )?
    .with_authentication([PresetAuth::Query("key")])
}
/// Regional [Cloud video operations](https://docs.cloud.google.com/vertex-ai/generative-ai/docs/video/extend-a-veo-video)
/// share one transport contract for generation and extension. The model and
/// project authorization remain decisions of the host.
/// # Errors
/// Rejects invalid Cloud project/region path segments or invalid built-in configuration.
pub fn vertex_veo_preset(project: &str, location: &str) -> Result<WirePreset<'static>> {
    if !crate::video::valid_segment(project)
        || location.is_empty()
        || location.len() > 63
        || !location
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        || location.starts_with('-')
        || location.ends_with('-')
        || location == "global"
    {
        return Err(norte_core::Error::InvalidInput(
            "expected a Cloud project and regional Vertex endpoint".into(),
        ));
    }
    let base = format!(
        "https://{location}-aiplatform.googleapis.com/v1/projects/{project}/locations/{location}/publishers/google"
    );
    WirePreset::new(
        GOOGLE_PROVIDER.parse()?,
        "google.vertex-veo".parse()?,
        &base,
        VIDEO,
    )?
    .with_authentication([PresetAuth::Bearer])
}
