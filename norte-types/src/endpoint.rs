//! What a vendor profile reaches, as typed endpoints instead of a path each
//! adapter spells for itself.
//!
//! A wire is a protocol, not a vendor: two vendors speaking the same wire differ
//! in their base URL, their auth and, sometimes, in where a resource lives. The
//! endpoint is the third of those, so it is data of the profile.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

macro_rules! endpoints {
    ($(($name:ident,$key:literal,$doc:literal)),+ $(,)?)=>{
        /// One configurable protocol endpoint. Identity describes the wire
        /// resource, not the model's capability or a global vendor registry.
        #[derive(Clone,Copy,Debug,PartialEq,Eq,PartialOrd,Ord,Hash,Serialize,Deserialize)]
        #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
        #[non_exhaustive]
        pub enum Endpoint {$(#[doc=$doc] #[serde(rename=$key)] $name,)+}
        impl Endpoint {
            /// Every endpoint a profile can name.
            #[must_use]
            pub const fn all()-> &'static [Self]{&[$(Self::$name,)+]}
            /// Stable profile key.
            #[must_use]
            pub const fn as_str(self)-> &'static str{match self {$(Self::$name=>$key,)+}}
        }
    };
}
endpoints!(
    (
        ChatClassification,
        "chat_classification",
        "Classify an ordered chat."
    ),
    (
        ChatModeration,
        "chat_moderation",
        "Moderate an ordered chat."
    ),
    (
        SpeechTranslation,
        "speech_translation",
        "Translate spoken audio."
    ),
    (
        AudioGeneration,
        "audio_generation",
        "Generate sound from a description."
    ),
    (MusicGeneration, "music_generation", "Generate music."),
    (VideoGeneration, "video_generation", "Start a video job."),
    (
        VideoOperation,
        "video_operation",
        "Retrieve a native video job snapshot."
    ),
    (Classification, "classification", "Native classification."),
    (
        Moderation,
        "moderation",
        "Score provider-native moderation categories."
    ),
    (Decision, "decision", "Make a bounded native decision."),
    (
        Inference,
        "inference",
        "Streaming conversational generation."
    ),
    (Responses, "responses", "Responses-style model generation."),
    (
        InferenceBlocking,
        "inference_blocking",
        "Blocking generation."
    ),
    (
        CountTokens,
        "count_tokens",
        "Native request token counting."
    ),
    (
        BatchSubmit,
        "batch_submit",
        "Submit one native inference job on a dedicated route."
    ),
    (
        BatchList,
        "batch_list",
        "List native inference jobs on a dedicated route."
    ),
    (BatchJobs, "batch_jobs", "Native batch job collection."),
    (Rerank, "rerank", "Rank documents relative to a query."),
    (Embedding, "embedding", "Turn model input into vectors."),
    (Models, "models", "List provider models."),
    (
        ImageGeneration,
        "image_generation",
        "Produce images from a prompt."
    ),
    (ImageEditing, "image_editing", "Transform existing images."),
    (
        SpeechRecognition,
        "speech_recognition",
        "Transcribe speech."
    ),
    (SpeechSynthesis, "speech_synthesis", "Synthesize speech."),
    (
        Realtime,
        "realtime",
        "Establish a native bidirectional session."
    ),
);

/// The paths of one profile, by operation.
///
/// A path is relative to the profile's base URL, and may carry the model's own
/// name where the wire puts it in the path (Gemini does): `{model}` is replaced
/// with the model id, without its `models/` prefix, and `{model}` alone is the
/// whole path when a wire has one.
pub type Endpoints = BTreeMap<Endpoint, String>;

/// The path of `endpoint`, with `{model}` filled from `model`.
#[must_use]
pub fn path_for(endpoints: &Endpoints, endpoint: Endpoint, model: &str) -> Option<String> {
    let name = model.strip_prefix("models/").unwrap_or(model);
    endpoints
        .get(&endpoint)
        .map(|path| path.replace("{model}", name))
}
