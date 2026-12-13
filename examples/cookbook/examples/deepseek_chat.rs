//! DeepSeek through the OpenAI Chat Completions wire.
//!
//! Set `DEEPSEEK_API_KEY` and `DEEPSEEK_MODEL`, then run:
//!
//! ```sh
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example deepseek_chat
//! ```

use std::error::Error;

use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::openai::{OpenAiChat, WIRE_CHAT};
use norte::{GenerationCapabilities, Modality, StreamingGranularity};

#[path = "support/model.rs"]
mod support;

const BASE_URL: &str = "https://api.deepseek.com";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let profile = VendorProfile::builder()
        .provider("deepseek")
        .wire(WIRE_CHAT)
        .base_url(BASE_URL)
        .endpoint(Endpoint::Inference, "chat/completions")
        .auth(AuthScheme::bearer(std::env::var("DEEPSEEK_API_KEY")?))
        .build()?;
    let model_id = std::env::var("DEEPSEEK_MODEL")?;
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
