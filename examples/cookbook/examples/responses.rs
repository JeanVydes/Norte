use std::{env, error::Error};

use futures_util::StreamExt;
use norte::{Capabilities, Message, Modality, Model, ModelRequest, StreamEvent};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let capabilities = Capabilities::builder()
        .input(Modality::Text)
        .output(Modality::Text)
        .build();
    let model = norte::presets::openai_responses(
        &env::var("OPENAI_MODEL")?,
        env::var("OPENAI_API_KEY")?,
        capabilities,
    )?;
    let mut stream = model
        .stream(ModelRequest::new(
            model.reference().clone(),
            vec![Message::user("Explain a prompt cache in one sentence.")],
        ))
        .await?;

    while let Some(event) = stream.next().await {
        if let StreamEvent::TextDelta { text, .. } = event? {
            print!("{text}");
        }
    }
    println!();
    Ok(())
}
