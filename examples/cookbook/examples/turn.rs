//! The engine's turn loop, reduced to its bones.
//!
//! A host that writes its own loop still gets the hard parts from the library:
//! `Model` streams neutral events and `StreamAccumulator` turns them into
//! `Part`s. What the host owns is the history — a `Vec<Message>` it grows and
//! sends again. This recipe runs three turns and prints each answer as it lands;
//! `tool_loop` adds the calls a model can ask for.
//!
//! ```sh
//! cargo run -p norte-cookbook --example turn
//! ```

use std::{env, error::Error};

use futures_util::StreamExt;
use norte::http::{AuthScheme, VendorProfile, WireAdapter as _};
use norte::openai::{OpenAiChat, WIRE_CHAT, openai_endpoints};
use norte::{
    Capabilities, Message, Modality, Model, ModelRef, ModelRequest, Role, StreamAccumulator,
    StreamEvent, StreamLimits, StreamingGranularity,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let reference = ModelRef::new("deployment".parse()?, env::var("NORTE_MODEL")?.parse()?);
    let profile = VendorProfile::new(
        reference.provider.clone(),
        WIRE_CHAT.parse()?,
        &env::var("NORTE_BASE_URL")?,
    )?
    .with_endpoints(openai_endpoints())
    .with_auth(AuthScheme::bearer(env::var("NORTE_API_KEY")?));
    let model = OpenAiChat::new(
        reference,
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
        // Ask the endpoint to cap each answer; billed usage is provider-reported.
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
