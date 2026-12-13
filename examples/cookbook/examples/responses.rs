use std::{env, error::Error};

use futures_util::StreamExt;
use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::openai::{OpenAiResponses, WIRE_RESPONSES};
use norte::{GenerationCapabilities, Message, Modality, Model, ModelRequest, StreamEvent};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let profile = VendorProfile::builder()
        .provider("openai")
        .wire(WIRE_RESPONSES)
        .base_url("https://api.openai.com/v1")
        .endpoint(Endpoint::Responses, "responses")
        .endpoint(Endpoint::CountTokens, "responses/input_tokens")
        .auth(AuthScheme::bearer(env::var("OPENAI_API_KEY")?))
        .build()?;
    let model = OpenAiResponses::new(
        ServiceBinding::builder(profile)
            .build()?
            .bind_model(env::var("OPENAI_MODEL")?)?,
        GenerationCapabilities::builder()
            .input(Modality::Text)
            .output(Modality::Text)
            .build()?,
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
