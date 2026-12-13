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
    (Files, "files", "Manage provider files."),
    (Uploads, "uploads", "Manage a provider file upload session."),
    (
        BatchEmbedding,
        "batch_embedding",
        "Embed multiple inputs synchronously through a batch method."
    ),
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
/// name where the wire puts it in the path (Gemini and Bedrock do): `{model}`
/// is replaced with the model id, without its `models/` prefix, as one encoded
/// URL path segment. A model id cannot add routes or traverse directories.
pub type Endpoints = BTreeMap<Endpoint, String>;

/// The path of `endpoint`, with `{model}` filled from `model`.
#[must_use]
pub fn path_for(endpoints: &Endpoints, endpoint: Endpoint, model: &str) -> Option<String> {
    let path = endpoints.get(&endpoint)?;
    let name = model.strip_prefix("models/").unwrap_or(model);
    Some(path.replace("{model}", &encode_path_segment(name)?))
}

/// Encodes an identifier as one URL path segment.
///
/// Slash characters and reserved bytes are escaped. Empty identifiers and
/// dot segments are rejected so an identifier cannot change its route.
#[must_use]
pub fn encode_path_segment(value: &str) -> Option<String> {
    if value.is_empty()
        || value
            .split('/')
            .any(|segment| matches!(segment, "." | ".."))
    {
        return None;
    }
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        let unreserved = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'~' | b'.');
        if unreserved {
            encoded.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    Some(encoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_ids_fill_one_encoded_path_segment_and_reject_traversal() {
        let endpoints = BTreeMap::from([(Endpoint::Inference, "model/{model}/converse".into())]);
        assert_eq!(
            path_for(&endpoints, Endpoint::Inference, "arn:aws:bedrock:model/a").as_deref(),
            Some("model/arn%3Aaws%3Abedrock%3Amodel%2Fa/converse")
        );
        assert!(path_for(&endpoints, Endpoint::Inference, "../secrets").is_none());
        assert!(path_for(&endpoints, Endpoint::Inference, "models/a/../b").is_none());
        assert_eq!(
            path_for(&endpoints, Endpoint::Inference, "models/gemini-1").as_deref(),
            Some("model/gemini-1/converse")
        );
        assert_eq!(
            encode_path_segment("files/a b/%").as_deref(),
            Some("files%2Fa%20b%2F%25")
        );
        assert!(encode_path_segment("..").is_none());
        assert!(encode_path_segment("").is_none());
    }
}
