//! OpenAI Responses with an explicitly configured service profile.
//!
//! Set `OPENAI_API_KEY` and `OPENAI_MODEL`, then run:
//!
//! ```sh
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example responses
//! ```

use std::{env, error::Error};

use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::openai::{OpenAiResponses, WIRE_RESPONSES};
use norte::stream::collect;
use norte::{GenerationCapabilities, Message, Modality, Model, ModelRequest};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let profile = VendorProfile::builder()
        .provider("openai")
        .wire(WIRE_RESPONSES)
        .base_url("https://api.openai.com/v1")
        .endpoint(Endpoint::Responses, "responses")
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
    let _response = collect(
        &model,
        ModelRequest::new(
            model.reference().clone(),
            vec![Message::user("Explain a prompt cache in one sentence.")],
        ),
    )
    .await?;
    Ok(())
}
