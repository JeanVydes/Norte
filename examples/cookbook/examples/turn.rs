//! The engine's turn loop, reduced to its bones.
//!
//! A host that writes its own loop still gets the hard parts from the library:
//! `Model` streams neutral events and `StreamAccumulator` turns them into
//! `Part`s. What the host owns is the history — a `Vec<Message>` it grows and
//! sends again. This recipe runs three turns and prints each answer as it lands;
//! `direct_tools` adds the calls a model can ask for.
//!
//! ```sh
//! cargo run -p norte-cookbook --example turn
//! ```

use std::error::Error;

use futures_util::StreamExt;
use norte::http::{AuthScheme, VendorProfile, WireAdapter as _};
use norte::openai::{OpenAiChat, WIRE_CHAT};
use norte::{
    Capabilities, Message, Modality, Model, ModelRequest, Role, StreamAccumulator, StreamEvent,
    StreamLimits, StreamingGranularity,
};

/// The endpoint, model and key this recipe talks to, spelled out so the file
/// can be copied and run without setting anything in the environment. A real
/// host reads them from its own configuration; a placeholder key is what a
/// recipe can ship, and the provider answers it with an authentication error.
const MODEL: &str = "openai/gpt-6.2-sol";
const ENDPOINT: &str = "https://openrouter.ai/api/v1";
const API_KEY: &str = "sk-or-REPLACE_ME";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let profile = VendorProfile::new("openrouter".parse()?, WIRE_CHAT.parse()?, ENDPOINT)?
        .with_endpoints(norte::openai::presets::openai_chat_preset()?.endpoints())
        .with_auth(AuthScheme::bearer(API_KEY));
    let model = OpenAiChat::new(
        format!("openrouter/{MODEL}").parse()?,
        profile,
        Capabilities::builder()
            .input(Modality::Text)
            .output(Modality::Text)
            .streaming(StreamingGranularity::Delta)
            .build(),
    )?;

    let mut history = vec![Message::system("Answer in one sentence.")];

    for question in [
        "What is a prompt cache?",
        "And what is a cache miss?",
        "And what breaks a prefix?",
    ] {
        history.push(Message::user(question));

        let mut request = ModelRequest::new(model.reference().clone(), history.clone());
        // Bound the answer; without a cap the vendor charges the full window.
        request.params.max_output_tokens = Some(1024);

        let mut stream = model.stream(request).await?;
        let mut accumulator = StreamAccumulator::new(StreamLimits::default());
        while let Some(event) = stream.next().await {
            let event = event?;
            if let StreamEvent::TextDelta { text, .. } = &event {
                print!("{text}");
            }
            accumulator.apply(event)?;
        }
        println!();

        let answer = Message::new(Role::Assistant, accumulator.finish()?.parts);
        history.push(answer);
    }
    Ok(())
}
