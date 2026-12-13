//! Anthropic Messages with explicit route, API key header, and version header.
//!
//! Set `ANTHROPIC_API_KEY` and `ANTHROPIC_MODEL`, then run:
//!
//! ```sh
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example anthropic_messages
//! ```

use std::error::Error;

use norte::anthropic::{AnthropicMessages, WIRE_MESSAGES};
use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::{GenerationCapabilities, Modality, StreamingGranularity};

#[path = "support/model.rs"]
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
    let model_id = std::env::var("ANTHROPIC_MODEL")?;
    let model = AnthropicMessages::new(
        ServiceBinding::builder(profile)
            .build()?
            .bind_model(model_id)?,
        GenerationCapabilities::builder()
            .input(Modality::Text)
            .output(Modality::Text)
            .streaming(StreamingGranularity::Delta)
            .build()?,
    )?;

    let _assembled = support::run(&model, "Explain a prompt cache in one sentence.").await?;
    Ok(())
}
