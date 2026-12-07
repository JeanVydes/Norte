//! What a vendor profile reaches, as typed endpoints instead of a path each
//! adapter spells for itself.
//!
//! A wire is a protocol, not a vendor: two vendors speaking the same wire differ
//! in their base URL, their auth and, sometimes, in where a resource lives. The
//! endpoint is the third of those, so it is data of the profile.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// One operation a profile can reach.
///
/// The variants are what the adapters send, not every operation a vendor has: a
/// wire that offers more (files, cached content) reaches them through the
/// endpoint's own path on its profile, without a variant of this enum.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Endpoint {
    /// A chat-style generation: the streaming call the engine opens for every
    /// turn of a wire whose resource is the conversation itself.
    Inference,
    /// A generation through the `Responses` resource, which `OpenAI` has beside
    /// the chat one.
    Responses,
    /// The blocking form of a generation, where a wire has one.
    InferenceBlocking,
    /// Counting the tokens of a prompt without generating.
    CountTokens,
    /// Turning content into vectors.
    Embedding,
    /// Listing the models a vendor offers, for discovery.
    Models,
}

impl Endpoint {
    /// Every endpoint a profile can name.
    #[must_use]
    pub fn all() -> &'static [Self] {
        &[
            Self::Inference,
            Self::Responses,
            Self::InferenceBlocking,
            Self::CountTokens,
            Self::Embedding,
            Self::Models,
        ]
    }

    /// The key this endpoint is written under in a profile.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inference => "inference",
            Self::Responses => "responses",
            Self::InferenceBlocking => "inference_blocking",
            Self::CountTokens => "count_tokens",
            Self::Embedding => "embedding",
            Self::Models => "models",
        }
    }
}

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
