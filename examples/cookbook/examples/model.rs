//! Stream a text answer from a host-configured Chat Completions endpoint.
//! See the cookbook README for the environment and command.

use std::{env, error::Error};

use futures_util::StreamExt;
use norte::http::{AuthScheme, VendorProfile, WireAdapter as _};
use norte::openai::{OpenAiChat, WIRE_CHAT, openai_endpoints};
use norte::{
    Capabilities, Message, Modality, Model, ModelRef, ModelRequest, StreamEvent,
    StreamingGranularity,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    // The prefix is a host-chosen identity, not part of the native model ID.
    let reference: ModelRef = format!("deployment/{}", env::var("NORTE_MODEL")?).parse()?;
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
    let request = ModelRequest::new(
        model.reference().clone(),
        vec![Message::user("What is a prompt cache?")],
    );
    let mut stream = model.stream(request).await?;
    while let Some(event) = stream.next().await {
        match event? {
            StreamEvent::TextDelta { text, .. } | StreamEvent::RefusalDelta { text, .. } => {
                print!("{text}")
            }
            _ => {}
        }
    }
    println!();
    Ok(())
}
