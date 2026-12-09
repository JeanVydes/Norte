//! Native service surfaces, independent of model capabilities.
use crate::{WIRE_CHAT, WIRE_EMBEDDINGS, WIRE_RESPONSES, endpoints};
use norte_core::{ProviderId, Result, WireFamily, operation::InferenceOperation as Op};
use norte_http::{
    Endpoint, Endpoints,
    vendor::{PresetAuth, PresetRoute, WirePreset},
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
#[derive(Clone, Copy)]
pub(super) struct Surface(&'static str, &'static [Route]);
pub(super) const CHAT_SURFACE: Surface = Surface(WIRE_CHAT, &[CHAT, MODELS]);
pub(super) const RESPONSES_SURFACE: Surface = Surface(WIRE_RESPONSES, &[RESPONSES, COUNT, MODELS]);
pub(super) const EMBEDDINGS_SURFACE: Surface = Surface(WIRE_EMBEDDINGS, &[EMBEDDING, MODELS]);

const BATCH_SURFACE: Surface = Surface("openai.batch", &[BATCH]);
const IMAGES_SURFACE: Surface = Surface("openai.images", &[GENERATED_IMAGE, EDITED_IMAGE]);
const AUDIO_SURFACE: Surface = Surface("openai.audio", &[TRANSCRIPTION, TRANSLATION, SPEECH]);
const REALTIME_SURFACE: Surface = Surface("openai.realtime", &[REALTIME]);
const DECISIONS_SURFACE: Surface = Surface("openai.decisions", &[DECISION]);
const MODERATIONS_SURFACE: Surface = Surface("openai.moderations", &[MODERATION]);

/// Credential-free native batch routes.
/// # Errors
/// Rejects invalid built-in configuration.
pub fn openai_batch_preset() -> Result<WirePreset<'static>> {
    BATCH_SURFACE.native()
}
/// Credential-free native images routes.
/// # Errors
/// Rejects invalid built-in configuration.
pub fn openai_images_preset() -> Result<WirePreset<'static>> {
    IMAGES_SURFACE.native()
}
/// Credential-free native audio routes.
/// # Errors
/// Rejects invalid built-in configuration.
pub fn openai_audio_preset() -> Result<WirePreset<'static>> {
    AUDIO_SURFACE.native()
}
/// Credential-free native realtime routes.
/// # Errors
/// Rejects invalid built-in configuration.
pub fn openai_realtime_preset() -> Result<WirePreset<'static>> {
    REALTIME_SURFACE.native()
}
/// Credential-free native decisions routes.
/// # Errors
/// Rejects invalid built-in configuration.
pub fn openai_decisions_preset() -> Result<WirePreset<'static>> {
    DECISIONS_SURFACE.native()
}
/// Credential-free native moderations routes.
/// # Errors
/// Rejects invalid built-in configuration.
pub fn openai_moderations_preset() -> Result<WirePreset<'static>> {
    MODERATIONS_SURFACE.native()
}
/// Credential-free native chat routes.
/// # Errors
/// Rejects invalid built-in configuration.
pub fn openai_chat_preset() -> Result<WirePreset<'static>> {
    CHAT_SURFACE.native()
}
/// Credential-free native responses routes.
/// # Errors
/// Rejects invalid built-in configuration.
pub fn openai_responses_preset() -> Result<WirePreset<'static>> {
    RESPONSES_SURFACE.native()
}
/// Credential-free native embeddings routes.
/// # Errors
/// Rejects invalid built-in configuration.
pub fn openai_embeddings_preset() -> Result<WirePreset<'static>> {
    EMBEDDINGS_SURFACE.native()
}
impl Surface {
    fn on(self, vendor: &str, base: &str) -> Result<WirePreset<'static>> {
        WirePreset::new(
            ProviderId::new(vendor)?,
            WireFamily::new(self.0)?,
            base,
            self.1,
        )?
        .with_authentication([PresetAuth::Bearer])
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
        BATCH_SURFACE,
        IMAGES_SURFACE,
        AUDIO_SURFACE,
        REALTIME_SURFACE,
        DECISIONS_SURFACE,
        MODERATIONS_SURFACE,
    ]
    .into_iter()
    .map(Surface::native)
    .collect()
}

/// Compatible Chat surface with public attribution headers and no native-only routes.
///
/// # Errors
/// Returns an error for invalid built-in configuration.
pub fn openrouter_preset() -> Result<WirePreset<'static>> {
    CHAT_SURFACE
        .on("openrouter", "https://openrouter.ai/api/v1")?
        .with_public_header("HTTP-Referer", "https://github.com/JeanVydes/Norte")?
        .with_public_header("X-Title", "Norte")
}

/// Mistral's [compatible Chat endpoint](https://docs.mistral.ai/inference/conversations/chat-completion),
/// not its independent Batch, moderation or classification protocols.
/// # Errors
/// Rejects an invalid built-in configuration.
pub fn mistral_chat_preset() -> Result<WirePreset<'static>> {
    Surface(WIRE_CHAT, &[CHAT]).on("mistral", "https://api.mistral.ai/openai/v1")
}
pub(super) fn endpoint_map(routes: &[Route]) -> Endpoints {
    routes
        .iter()
        .map(|r| (r.endpoint, r.path.to_owned()))
        .collect()
}
