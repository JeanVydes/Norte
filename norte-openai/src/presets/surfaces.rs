//! Named presets for native and compatible service surfaces.
use crate::{
    WIRE_BATCH, WIRE_CHAT, WIRE_DECISIONS, WIRE_EMBEDDINGS, WIRE_FILES, WIRE_MEDIA,
    WIRE_MODERATION, WIRE_REALTIME, WIRE_RESPONSES, endpoints,
};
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
const FILES: Route = Route::new(Endpoint::Files, "files", None);
const UPLOADS: Route = Route::new(Endpoint::Uploads, "uploads", None);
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

const BATCH_SURFACE: Surface = Surface(WIRE_BATCH, &[BATCH]);
const FILES_SURFACE: Surface = Surface(WIRE_FILES, &[FILES, UPLOADS]);
const REALTIME_SURFACE: Surface = Surface(WIRE_REALTIME, &[REALTIME]);
const DECISION_SURFACE: Surface = Surface(WIRE_DECISIONS, &[DECISION]);
const MODERATION_SURFACE: Surface = Surface(WIRE_MODERATION, &[MODERATION]);
const MEDIA_SURFACE: Surface = Surface(
    WIRE_MEDIA,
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
pub fn chat() -> Result<WirePreset<'static>> {
    CHAT_SURFACE.native()
}

/// Inspect the native Responses surface.
///
/// # Errors
/// Returns an error for invalid built-in configuration.
pub fn responses() -> Result<WirePreset<'static>> {
    RESPONSES_SURFACE.native()
}

/// Inspect the native embeddings surface.
///
/// # Errors
/// Returns an error for invalid built-in configuration.
pub fn embeddings() -> Result<WirePreset<'static>> {
    EMBEDDINGS_SURFACE.native()
}

/// The `OpenAI` Batch control surface. Supply its file references through a Files port.
///
/// # Errors
/// Returns an error for invalid built-in configuration.
pub fn batch() -> Result<WirePreset<'static>> {
    BATCH_SURFACE.native()
}

/// The native Files and Uploads resource surfaces.
///
/// # Errors
/// Returns an error for invalid built-in configuration.
pub fn files() -> Result<WirePreset<'static>> {
    FILES_SURFACE.native()
}

/// The `OpenAI` Images and Audio surface.
///
/// # Errors
/// Returns an error for invalid built-in configuration.
pub fn media() -> Result<WirePreset<'static>> {
    MEDIA_SURFACE.native()
}

/// The native bidirectional realtime surface.
///
/// # Errors
/// Returns an error for invalid built-in configuration.
pub fn realtime() -> Result<WirePreset<'static>> {
    REALTIME_SURFACE.native()
}

/// The native bounded decision surface.
///
/// # Errors
/// Returns an error for invalid built-in configuration.
pub fn decision() -> Result<WirePreset<'static>> {
    DECISION_SURFACE.native()
}

/// The native moderation surface.
///
/// # Errors
/// Returns an error for invalid built-in configuration.
pub fn moderation() -> Result<WirePreset<'static>> {
    MODERATION_SURFACE.native()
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
/// Files/Uploads have their own service surface and endpoint profile.
///
/// # Errors
/// Returns an error for invalid built-in configuration.
pub fn all() -> Result<Vec<WirePreset<'static>>> {
    [
        CHAT_SURFACE,
        RESPONSES_SURFACE,
        EMBEDDINGS_SURFACE,
        BATCH_SURFACE,
        FILES_SURFACE,
        MEDIA_SURFACE,
        REALTIME_SURFACE,
        DECISION_SURFACE,
        MODERATION_SURFACE,
    ]
    .into_iter()
    .map(Surface::native)
    .collect()
}

/// Compatible Chat surface with public `OpenRouter` attribution headers.
///
/// # Errors
/// Returns an error for invalid built-in configuration.
pub fn openrouter_chat() -> Result<WirePreset<'static>> {
    Ok(CHAT_SURFACE
        .on("openrouter", "https://openrouter.ai/api/v1")?
        .with_default_header("HTTP-Referer", "https://github.com/JeanVydes/Norte")
        .with_default_header("X-Title", "Norte"))
}
