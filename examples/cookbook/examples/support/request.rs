//! Shared entry point for caller-built generation requests.

use norte::{Accumulated, Model, ModelRequest, Result};

#[path = "stream.rs"]
mod stream;

/// Streams and assembles a request without depending on its provider adapter.
pub async fn run(model: &dyn Model, request: ModelRequest) -> Result<Accumulated> {
    stream::consume(model, request).await
}
