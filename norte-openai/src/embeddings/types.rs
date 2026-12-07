//! The typed request body of the `openai.embeddings` wire.
//!
//! The body is three fields, so it is one struct serialized with `serde`
//! rather than a `serde_json::json!` map: a misspelled key is a compile error.
//! `input` stays a [`Value`] because the wire takes one string for one input
//! and an array for several, a shape the request decides at runtime.

use serde::Serialize;
use serde_json::Value;

/// The body of one `POST /embeddings`.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct EmbeddingsBody {
    pub model: String,
    pub input: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub encoding_format: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dimensions: Option<u32>,
}
