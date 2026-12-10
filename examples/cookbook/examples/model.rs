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
use norte::http::{AuthScheme, VendorProfile, WireAdapter as _};
use norte::openai::{OpenAiChat, WIRE_CHAT};
use norte::{Capabilities, Message, Modality, Model, ModelRequest, StreamingGranularity};

/// The endpoint, model and key this recipe talks to, spelled out so the file
/// can be copied and run without setting anything in the environment. A real
/// host reads them from its own configuration; a placeholder key is what a
/// recipe can ship, and the provider answers it with an authentication error.
const MODEL: &str = "openai/gpt-6.2-sol";
const ENDPOINT: &str = "https://openrouter.ai/api/v1";
const API_KEY: &str = "sk-or-REPLACE_ME";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let model = OpenAiChat::new(
        format!("openrouter/{MODEL}").parse()?,
        VendorProfile::new("openrouter".parse()?, WIRE_CHAT.parse()?, ENDPOINT)?
            .with_endpoints(norte::openai::presets::openai_chat_preset()?.endpoints())
            .with_auth(AuthScheme::bearer(API_KEY)),
        Capabilities::builder()
            .input(Modality::Text)
            .output(Modality::Text)
            .streaming(StreamingGranularity::Delta)
            .build(),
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
