//! Native service surfaces. A legacy profile may address sibling routes, but those
//! routes do not become capabilities of its own adapter.
use crate::{WIRE_CHAT, WIRE_EMBEDDINGS, WIRE_RESPONSES, endpoints};
use norte_core::{ProviderId, Result, WireFamily, operation::InferenceOperation as Op};
use norte_http::{
    Endpoint, Endpoints,
    vendor::{PresetRoute, WirePreset},
};

pub(super) type Route = PresetRoute<'static>;
const CHAT: Route = Route::new(
    Endpoint::Inference,
    endpoints::CHAT.relative,
    Some(Op::Generation),
);
const RESPONSES: Route = Route::new(
    Endpoint::Responses,
    endpoints::RESPONSES.relative,
    Some(Op::Generation),
);
const EMBEDDING: Route = Route::new(
    Endpoint::Embedding,
    endpoints::EMBEDDINGS.relative,
    Some(Op::Embeddings),
);
const MODELS: Route = Route::new(Endpoint::Models, "models", None);
const COUNT: Route = Route::new(
    Endpoint::CountTokens,
    "responses/input_tokens",
    Some(Op::CountTokens),
);
const BATCH: Route = Route::new(Endpoint::BatchJobs, "batches", Some(Op::Batch));
const GENERATED_IMAGE: Route = Route::new(
    Endpoint::ImageGeneration,
    "images/generations",
    Some(Op::ImageGeneration),
);
const EDITED_IMAGE: Route = Route::new(
    Endpoint::ImageEditing,
    "images/edits",
    Some(Op::ImageEditing),
);
const TRANSCRIPTION: Route = Route::new(
    Endpoint::SpeechRecognition,
    "audio/transcriptions",
    Some(Op::Transcription),
);
const TRANSLATION: Route = Route::new(
    Endpoint::SpeechTranslation,
    "audio/translations",
    Some(Op::Transcription),
);
const SPEECH: Route = Route::new(
    Endpoint::SpeechSynthesis,
    "audio/speech",
    Some(Op::SpeechSynthesis),
);
const REALTIME: Route = Route::new(Endpoint::Realtime, "realtime", Some(Op::Realtime));
const DECISION: Route = Route::new(Endpoint::Decision, "decisions", Some(Op::Decision));
const MODERATION: Route = Route::new(
    Endpoint::Moderation,
    endpoints::MODERATIONS.relative,
    Some(Op::Moderation),
);

pub(super) const COMPATIBLE: &[Route] = &[CHAT, RESPONSES, EMBEDDING, MODELS];
pub(super) const NATIVE: &[Route] = &[
    BATCH,
    GENERATED_IMAGE,
    EDITED_IMAGE,
    TRANSCRIPTION,
    TRANSLATION,
    SPEECH,
    REALTIME,
];

#[derive(Clone, Copy)]
pub(super) struct Surface(&'static str, &'static [Route]);
pub(super) const CHAT_SURFACE: Surface = Surface(WIRE_CHAT, &[CHAT, MODELS]);
pub(super) const RESPONSES_SURFACE: Surface = Surface(WIRE_RESPONSES, &[RESPONSES, COUNT, MODELS]);
pub(super) const EMBEDDINGS_SURFACE: Surface = Surface(WIRE_EMBEDDINGS, &[EMBEDDING, MODELS]);

impl Surface {
    fn on(self, vendor: &str, base: &str) -> Result<WirePreset<'static>> {
        WirePreset::new(
            ProviderId::new(vendor)?,
            WireFamily::new(self.0)?,
            base,
            self.1,
        )
    }
    pub(super) fn native(self) -> Result<WirePreset<'static>> {
        self.on("openai", "https://api.openai.com/v1")
    }
}

/// Native transport surfaces represented by Norte's configurable endpoints. Inspect
/// them without creating a model, handling credentials or selecting an adapter.
/// Files/Uploads use a separate resource API, not entries in the endpoint map.
///
/// # Errors
/// Returns an error for invalid built-in configuration.
pub fn openai_presets() -> Result<Vec<WirePreset<'static>>> {
    [
        CHAT_SURFACE,
        RESPONSES_SURFACE,
        EMBEDDINGS_SURFACE,
        Surface("openai.batch", &[BATCH]),
        Surface("openai.images", &[GENERATED_IMAGE, EDITED_IMAGE]),
        Surface("openai.audio", &[TRANSCRIPTION, TRANSLATION, SPEECH]),
        Surface("openai.realtime", &[REALTIME]),
        Surface("openai.decisions", &[DECISION]),
        Surface("openai.moderations", &[MODERATION]),
    ]
    .into_iter()
    .map(Surface::native)
    .collect()
}

/// Compatible Chat surface without native-only operations. The convenience
/// constructor separately adds public `OpenRouter` attribution headers and the
/// historical map of compatible paths.
///
/// # Errors
/// Returns an error for invalid built-in configuration.
pub fn openrouter_preset() -> Result<WirePreset<'static>> {
    CHAT_SURFACE.on("openrouter", "https://openrouter.ai/api/v1")
}

pub(super) fn endpoint_map(routes: &[Route]) -> Endpoints {
    routes
        .iter()
        .map(|r| (r.endpoint, r.path.to_owned()))
        .collect()
}
