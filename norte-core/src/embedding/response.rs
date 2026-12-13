//! Embedding response values and the embedding model port.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{EmbeddingCapabilities, EmbeddingRequest};
use crate::error::Result;
use crate::id::ModelRef;

/// One vector, and which input it is the answer for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Embedding {
    /// The position of the input this vector belongs to.
    pub index: u32,
    /// The vector itself, always floats however the wire encoded it.
    pub vector: Vec<f32>,
}

/// The tokens an embedding call was billed for.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct EmbeddingUsage {
    /// Prompt tokens, as the vendor counted them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    /// Whatever the vendor reported and this vocabulary does not model, kept
    /// verbatim under its own key.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub vendor: BTreeMap<String, Value>,
}

/// What an embedding call answered with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EmbeddingResponse {
    /// The model that answered, which may be a resolved alias.
    pub model: ModelRef,
    /// One vector per input, ordered by [`Embedding::index`].
    pub embeddings: Vec<Embedding>,
    /// What the call was billed for.
    pub usage: EmbeddingUsage,
}

impl EmbeddingResponse {
    /// The vector of the input at `index`.
    #[must_use]
    pub fn get(&self, index: u32) -> Option<&Embedding> {
        self.embeddings
            .iter()
            .find(|embedding| embedding.index == index)
    }
}

/// The port that turns content into vectors.
///
/// It is the embedding counterpart of [`crate::Model`]: a contract an
/// adapter implements and a host calls with its own data. It runs nothing by
/// itself and creates no session.
#[async_trait::async_trait]
pub trait EmbeddingModel: Send + Sync {
    /// The exact model this port answers for, as the host named it.
    fn reference(&self) -> &ModelRef;

    /// What this model declares it can do.
    fn capabilities(&self) -> &EmbeddingCapabilities;

    /// Embeds every input of `request`, one vector each.
    ///
    /// The vectors come back indexed by input position; an adapter that
    /// receives them out of order sorts them before answering.
    ///
    /// # Errors
    ///
    /// Returns a transport or wire error when the request cannot run.
    async fn embed(&self, request: EmbeddingRequest) -> Result<EmbeddingResponse>;
}
