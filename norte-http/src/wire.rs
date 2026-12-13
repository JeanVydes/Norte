//! Generation-specific request inspection and stream decoding.

use norte_core::{Model, ModelRequest, ModelStream, Result};
use serde_json::Value;

use crate::quirk::Quirks;

/// Codec operations that only conversational generation adapters implement.
///
/// Embeddings and other non-generative operations use their own request and
/// response contracts and do not implement this trait.
pub trait GenerationWire: Model {
    /// Framed response type consumed by this generation codec.
    type WireStream;

    /// The profile's already validated deviations for this adapter.
    fn profile_quirks(&self) -> &Quirks;

    /// Encodes a neutral generation request with a specific quirk set.
    ///
    /// # Errors
    /// Returns codec or capability errors when the request cannot be represented.
    fn request_body_with_quirks(&self, request: &ModelRequest, quirks: &Quirks) -> Result<Value>;

    /// Encodes a request using the quirks selected by the bound profile.
    ///
    /// # Errors
    /// Returns what [`Self::request_body_with_quirks`] returns.
    fn request_body(&self, request: &ModelRequest) -> Result<Value> {
        self.request_body_with_quirks(request, self.profile_quirks())
    }

    /// Maps a framed provider stream into neutral generation events.
    fn decode_stream(&self, stream: Self::WireStream) -> ModelStream;
}
