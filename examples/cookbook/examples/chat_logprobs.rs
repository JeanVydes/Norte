//! OpenAI Chat Completions with token log probabilities.
//!
//! Log probabilities are wire-dependent and are reported as informational
//! stream events. The shared consumer retains the generated parts while
//! reporting the count of probability entries without printing token data.
//!
//! Set `OPENAI_API_KEY` and `OPENAI_MODEL`, then run:
//!
//! ```sh
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example chat_logprobs
//! ```

use std::error::Error;

use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::openai::{OpenAiChat, WIRE_CHAT};
use norte::{Feature, GenerationCapabilities, Message, Modality, Model, ModelRequest};

#[path = "support/request.rs"]
mod support;

const BASE_URL: &str = "https://api.openai.com/v1";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let profile = VendorProfile::builder()
        .provider("openai")
        .wire(WIRE_CHAT)
        .base_url(BASE_URL)
        .endpoint(Endpoint::Inference, "chat/completions")
        .auth(AuthScheme::bearer(std::env::var("OPENAI_API_KEY")?))
        .build()?;
    let model = OpenAiChat::new(
        ServiceBinding::builder(profile)
            .build()?
            .bind_model(std::env::var("OPENAI_MODEL")?)?,
        GenerationCapabilities::builder()
            .input(Modality::Text)
            .output(Modality::Text)
            .feature(Feature::Logprobs)
            .build()?,
    )?;
    let mut request = ModelRequest::new(
        model.reference().clone(),
        vec![Message::user("Say the word 'green'.")],
    );
    request.params.logprobs = Some(1);

    let _answer = support::run(&model, request).await?;
    Ok(())
}
