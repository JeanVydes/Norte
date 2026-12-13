//! Shared text-request entry point for simple provider recipes.

use norte::{Accumulated, Message, Model, ModelRequest, Result};

#[path = "stream.rs"]
mod stream;

/// Sends one text prompt through a provider-neutral [`Model`] reference.
pub async fn run(model: &dyn Model, prompt: &str) -> Result<Accumulated> {
    let request = ModelRequest::new(model.reference().clone(), vec![Message::user(prompt)]);
    stream::consume(model, request).await
}
