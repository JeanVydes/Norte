//! Anthropic Messages cache boundaries and assistant-history replay.
//!
//! Set `ANTHROPIC_API_KEY` and `ANTHROPIC_MODEL`, then run:
//!
//! ```sh
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example anthropic_continuity
//! ```
//!
//! `ContinuityToken` is opaque to the shared stream consumer. The assistant
//! parts from the first response are replayed unchanged, so a Messages
//! signature remains owned by the Messages adapter and is not translated into
//! another wire's opaque block.

use std::error::Error;

use norte::anthropic::{AnthropicMessages, WIRE_MESSAGES};
use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::{
    CacheMechanism, GenerationCapabilities, Message, Modality, Model, ModelRequest, Role,
    StreamingGranularity,
};

#[path = "support/request.rs"]
mod support;

const BASE_URL: &str = "https://api.anthropic.com/v1";
const API_VERSION: &str = "2023-06-01";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let profile = VendorProfile::builder()
        .provider("anthropic")
        .wire(WIRE_MESSAGES)
        .base_url(BASE_URL)
        .endpoint(Endpoint::Inference, "messages")
        .header("anthropic-version", API_VERSION)
        .auth(AuthScheme::header(
            "x-api-key",
            std::env::var("ANTHROPIC_API_KEY")?,
        ))
        .build()?;
    let model = AnthropicMessages::new(
        ServiceBinding::builder(profile)
            .build()?
            .bind_model(std::env::var("ANTHROPIC_MODEL")?)?,
        GenerationCapabilities::builder()
            .input(Modality::Text)
            .output(Modality::Text)
            .streaming(StreamingGranularity::Delta)
            .cache_mechanism(CacheMechanism::Explicit)
            .build()?,
    )?;

    let system = Message::system("Answer briefly and preserve the stated code word.");
    let first_user = Message::user("Remember the synthetic code word AMBER.");
    let mut first_request = ModelRequest::new(
        model.reference().clone(),
        vec![system.clone(), first_user.clone()],
    );
    first_request.cache_boundaries = vec![1];
    let first = support::run(&model, first_request).await?;

    let mut history = vec![
        system,
        first_user,
        Message::new(Role::Assistant, first.parts),
    ];
    history.push(Message::user("What was the code word?"));
    let mut continuation = ModelRequest::new(model.reference().clone(), history);
    continuation.cache_boundaries = vec![1];
    let _second = support::run(&model, continuation).await?;
    Ok(())
}
