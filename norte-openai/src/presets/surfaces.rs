//! Named presets for native and compatible service surfaces.
use crate::{WIRE_CHAT, WIRE_EMBEDDINGS, WIRE_RESPONSES, endpoints};
use norte_core::{ProviderId, Result, WireFamily, operation::InferenceOperation as Op};
use norte_http::{
    AuthRequirement, Endpoint,
    vendor::{PresetResource, PresetRoute, WirePreset},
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
const BATCH: Route = Route::new(Endpoint::BatchJobs, "batches", Some(Op::Batch))
    .with_resources(&[PresetResource::ProviderFiles]);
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

#[derive(Clone, Copy)]
pub(super) struct Surface(&'static str, &'static [Route]);
pub(super) const CHAT_SURFACE: Surface = Surface(WIRE_CHAT, &[CHAT, MODELS]);
pub(super) const RESPONSES_SURFACE: Surface = Surface(WIRE_RESPONSES, &[RESPONSES, COUNT, MODELS]);
pub(super) const EMBEDDINGS_SURFACE: Surface = Surface(WIRE_EMBEDDINGS, &[EMBEDDING, MODELS]);

const BATCH_SURFACE: Surface = Surface("openai.batch", &[BATCH]);
const MEDIA_SURFACE: Surface = Surface(
    "openai.media",
    &[
        GENERATED_IMAGE,
        EDITED_IMAGE,
        TRANSCRIPTION,
        TRANSLATION,
        SPEECH,
    ],
);

/// Inspect the native Chat Completions surface.
///
/// # Errors
/// Returns an error for invalid built-in configuration.
pub fn openai_chat_preset() -> Result<WirePreset<'static>> {
    CHAT_SURFACE.native()
}

/// Inspect the native Responses surface.
///
/// # Errors
/// Returns an error for invalid built-in configuration.
pub fn openai_responses_preset() -> Result<WirePreset<'static>> {
    RESPONSES_SURFACE.native()
}

/// Inspect the native embeddings surface.
///
/// # Errors
/// Returns an error for invalid built-in configuration.
pub fn openai_embeddings_preset() -> Result<WirePreset<'static>> {
    EMBEDDINGS_SURFACE.native()
}

/// The `OpenAI` Batch control surface. Supply its file references through a Files port.
///
/// # Errors
/// Returns an error for invalid built-in configuration.
pub fn openai_batch_preset() -> Result<WirePreset<'static>> {
    BATCH_SURFACE.native()
}

/// The `OpenAI` Images and Audio surface.
///
/// # Errors
/// Returns an error for invalid built-in configuration.
pub fn openai_media_preset() -> Result<WirePreset<'static>> {
    MEDIA_SURFACE.native()
}

impl Surface {
    fn on(self, vendor: &str, base: &str) -> Result<WirePreset<'static>> {
        Ok(WirePreset::new(
            ProviderId::new(vendor)?,
            WireFamily::new(self.0)?,
            base,
            self.1,
        )?
        .with_auth_requirement(AuthRequirement::Bearer))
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
        MEDIA_SURFACE,
        Surface("openai.realtime", &[REALTIME]),
        Surface("openai.decisions", &[DECISION]),
        Surface("openai.moderations", &[MODERATION]),
    ]
    .into_iter()
    .map(Surface::native)
    .collect()
}

/// Compatible Chat surface with public `OpenRouter` attribution headers.
///
/// # Errors
/// Returns an error for invalid built-in configuration.
pub fn openrouter_preset() -> Result<WirePreset<'static>> {
    Ok(CHAT_SURFACE
        .on("openrouter", "https://openrouter.ai/api/v1")?
        .with_default_header("HTTP-Referer", "https://github.com/JeanVydes/Norte")
        .with_default_header("X-Title", "Norte"))
}
