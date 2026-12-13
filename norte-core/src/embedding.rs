//! Embedding models: the port that turns content into vectors, and the types a
//! request and its answer are made of.
//!
//! It is deliberately not [`crate::Model`]: an embedding call has no
//! conversation, no stream events and no parts to fold. Its input is a batch of
//! content, its output is one vector per input plus usage, and there is nothing
//! to stream because a vector only exists when it is whole.

mod capabilities;
mod request;
mod response;

pub use capabilities::{EmbeddingCapabilities, EmbeddingCapabilitiesBuilder};
pub use request::{EmbeddingInput, EmbeddingRequest, EncodingFormat};
pub use response::{Embedding, EmbeddingModel, EmbeddingResponse, EmbeddingUsage};
