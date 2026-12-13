//! Gemini `generateContent` streaming with explicit service configuration.
//!
//! Set `GEMINI_API_KEY` and `GEMINI_MODEL`, then run:
//!
//! ```sh
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example gemini_generate
//! ```

use std::error::Error;

use norte::gemini::{GeminiGenerate, WIRE_GENERATE};
use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::{GenerationCapabilities, Modality, StreamingGranularity};

#[path = "support/model.rs"]
mod support;

const BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let profile = VendorProfile::builder()
        .provider("google")
        .wire(WIRE_GENERATE)
        .base_url(BASE_URL)
        .endpoint(
            Endpoint::Inference,
            "models/{model}:streamGenerateContent?alt=sse",
        )
        .auth(AuthScheme::header(
            "x-goog-api-key",
            std::env::var("GEMINI_API_KEY")?,
        ))
        .build()?;
    let model_id = std::env::var("GEMINI_MODEL")?;
    let model = GeminiGenerate::new(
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
