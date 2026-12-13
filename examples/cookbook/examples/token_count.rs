//! Count the request input through the bound model's native Responses endpoint.
//!
//! ```sh
//! OPENAI_API_KEY=... OPENAI_MODEL=... cargo run --manifest-path examples/cookbook/Cargo.toml --example token_count
//! ```

use std::error::Error;

use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::openai::{OpenAiResponses, WIRE_RESPONSES};
use norte::token_count::TokenCounter;
use norte::{GenerationCapabilities, Message, Modality, Model, ModelRequest, StreamingGranularity};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let model_id = std::env::var("OPENAI_MODEL")?;
    let profile = VendorProfile::builder()
        .provider("openai")
        .wire(WIRE_RESPONSES)
        .base_url("https://api.openai.com/v1")
        .endpoint(Endpoint::Responses, "responses")
        .endpoint(Endpoint::CountTokens, "responses/input_tokens")
        .auth(AuthScheme::bearer(std::env::var("OPENAI_API_KEY")?))
        .build()?;
    let model = OpenAiResponses::new(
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
            Message::system("Summarize the request in one sentence."),
            Message::user("Count these input tokens without generating a response."),
        ],
    );
    let input_tokens = model.count_input_tokens(&request).await?;
    println!("provider-reported input token count: {input_tokens}");
    Ok(())
}
