//! A provider-blind request through the `Model` contract.
//!
//! `Model` is a port, and the engine is only one of its clients. This recipe
//! The service is configured explicitly, then passed to code that accepts only
//! `&dyn Model`. That code consumes events, merges wire-owned continuity,
//! assembles parts, recovers partial output after a stream error, and reports
//! finish reason and usage.
//!
//! Every native adapter implements this streaming primitive. To collect a
//! single neutral assistant message, use `norte::stream::collect(&model, request)`;
//! it assembles the same stream and does not imply a separate native blocking
//! HTTP endpoint.
//!
//! ```sh
//! OPENROUTER_API_KEY=... OPENROUTER_MODEL=... \
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example model
//! ```

use std::error::Error;

use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::openai::{OpenAiChat, WIRE_CHAT};
use norte::{GenerationCapabilities, Message, Modality, Model, ModelRequest, StreamingGranularity};

#[path = "support/request.rs"]
mod support;

/// The provider and endpoint are examples; the model and credential come from the host.
const ENDPOINT: &str = "https://openrouter.ai/api/v1";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let profile = VendorProfile::builder()
        .provider("openrouter")
        .wire(WIRE_CHAT)
        .base_url(ENDPOINT)
        .endpoint(Endpoint::Inference, "chat/completions")
        .auth(AuthScheme::bearer(std::env::var("OPENROUTER_API_KEY")?))
        .build()?;
    let model_id = std::env::var("OPENROUTER_MODEL")?;
    let model = OpenAiChat::new(
        ServiceBinding::builder(profile)
            .build()?
            .bind_model(model_id)?,
        GenerationCapabilities::builder()
            .input(Modality::Text)
            .output(Modality::Text)
            .streaming(StreamingGranularity::Delta)
            .build()?,
    )?;

    let request = ModelRequest::new(
        model.reference().clone(),
        vec![
            Message::system("Answer in one sentence."),
            Message::user("What is a prompt cache?"),
        ],
    );
    let _assembled = support::run(&model, request).await?;
    Ok(())
}
