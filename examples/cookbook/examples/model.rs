//! One request to a model, with no engine at all.
//!
//! `Model` is a port, and the engine is only one of its clients. This recipe
//! builds the provider and the model, prints the body the adapter sends, and
//! then prints every `StreamEvent` as it arrives. Nothing is assembled,
//! committed or sent back.
//!
//! ```sh
//! cargo run -p norte-cookbook --example model
//! ```

use std::error::Error;

use futures_util::StreamExt;
use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::openai::{OpenAiChat, WIRE_CHAT};
use norte::{GenerationCapabilities, Message, Modality, Model, ModelRequest, StreamingGranularity};

/// The endpoint and model are examples; the credential comes from the host environment.
const MODEL: &str = "openai/gpt-6.2-sol";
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
    let model = OpenAiChat::new(
        ServiceBinding::builder(profile)
            .build()?
            .bind_model(MODEL)?,
        GenerationCapabilities::builder()
            .input(Modality::Text)
            .output(Modality::Text)
            .streaming(StreamingGranularity::Delta)
            .build()?,
    )?;

    let mut stream = model
        .stream(ModelRequest::new(
            model.reference().clone(),
            vec![
                Message::system("Answer in one sentence."),
                Message::user("What is a prompt cache?"),
            ],
        ))
        .await?;

    while let Some(event) = stream.next().await {
        println!("{:?}", event?);
    }

    Ok(())
}
