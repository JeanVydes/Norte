//! A host-defined deployment that speaks the OpenAI Chat Completions wire.
//!
//! Set `NORTE_CUSTOM_BASE_URL`, `NORTE_CUSTOM_CHAT_PATH`, `NORTE_CUSTOM_API_KEY`,
//! and `NORTE_CUSTOM_MODEL`. The path is relative to the configured origin.
//!
//! ```sh
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example custom_chat
//! ```

use std::error::Error;

use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::openai::{OpenAiChat, WIRE_CHAT};
use norte::{GenerationCapabilities, Modality, StreamingGranularity};

#[path = "support/model.rs"]
mod support;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let profile = VendorProfile::builder()
        .provider("host-custom")
        .wire(WIRE_CHAT)
        .base_url(std::env::var("NORTE_CUSTOM_BASE_URL")?)
        .endpoint(
            Endpoint::Inference,
            std::env::var("NORTE_CUSTOM_CHAT_PATH")?,
        )
        .auth(AuthScheme::bearer(std::env::var("NORTE_CUSTOM_API_KEY")?))
        .build()?;
    let model_id = std::env::var("NORTE_CUSTOM_MODEL")?;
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

    let _assembled = support::run(&model, "Explain a prompt cache in one sentence.").await?;
    Ok(())
}
