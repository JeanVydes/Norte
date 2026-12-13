//! The engine's turn loop, reduced to its bones.
//!
//! A host that writes its own loop still gets the hard parts from the library:
//! `Model` streams neutral events and `StreamAccumulator` turns them into
//! `Part`s. What the host owns is the history — a `Vec<Message>` it grows and
//! sends again. This recipe runs three turns and prints each answer as it lands;
//! `direct_tools` adds the calls a model can ask for.
//!
//! ```sh
//! OPENROUTER_API_KEY=... OPENROUTER_MODEL=... \
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example turn
//! ```

use std::error::Error;

use futures_util::StreamExt;
use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::openai::{OpenAiChat, WIRE_CHAT};
use norte::{
    GenerationCapabilities, Message, Modality, Model, ModelRequest, Role, StreamAccumulator,
    StreamEvent, StreamLimits, StreamingGranularity,
};

/// The endpoint is an example; the model and credential come from the host environment.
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
