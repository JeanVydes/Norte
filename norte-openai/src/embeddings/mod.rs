//! The `OpenAI` embeddings surface: the `embeddings` endpoint of the profile.
//!
//! It is its own wire (`openai.embeddings`) because the body is not a chat
//! body: one `input`, an optional width and an optional encoding, and the
//! answer is a list of vectors with their indices and a usage object. Sharing
//! the chat family would leak one surface's quirks into the other.

mod adapter;
mod answer;
mod input;
mod types;

pub use adapter::OpenAiEmbeddings;
