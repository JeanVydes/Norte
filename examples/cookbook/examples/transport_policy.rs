//! A manually selected HTTP client policy on a live OpenAI Responses call.
//!
//! ```sh
//! OPENAI_API_KEY=... OPENAI_MODEL=... \
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example transport_policy
//! ```
//!
//! `request_timeout` limits opening a streamed response; `stream_idle_timeout`
//! bounds silence between events. Only connection failures known not to have
//! reached the provider are retried by the built-in client.

use std::{error::Error, sync::Arc, time::Duration};

use futures_util::StreamExt;
use norte::http::{
    AuthScheme, Endpoint, HttpClient, ServiceBinding, TransportPolicy, VendorProfile,
};
use norte::{GenerationCapabilities, Message, Modality, Model, ModelRequest, StreamEvent};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let profile = VendorProfile::builder()
        .provider("openai")
        .wire("openai.responses")
        .base_url("https://api.openai.com/v1")
        .endpoint(Endpoint::Responses, "responses")
        .auth(AuthScheme::bearer(std::env::var("OPENAI_API_KEY")?))
        .build()?;
    let policy = TransportPolicy {
        max_retries: 1,
        base: Duration::from_millis(250),
        max: Duration::from_secs(1),
        connect_timeout: Duration::from_secs(10),
        request_timeout: Some(Duration::from_secs(90)),
        stream_idle_timeout: Some(Duration::from_secs(45)),
    };
    let transport = Arc::new(HttpClient::with_policy(policy)?);
    let service = ServiceBinding::builder(profile)
        .transport(transport)
        .build()?;
    let model = norte::openai::OpenAiResponses::new(
        service.bind_model(std::env::var("OPENAI_MODEL")?)?,
        GenerationCapabilities::builder()
            .input(Modality::Text)
            .output(Modality::Text)
            .build()?,
    )?;
    let mut stream = model
        .stream(ModelRequest::new(
            model.reference().clone(),
            vec![Message::user(
                "Explain the HTTP stream idle timeout in one sentence.",
            )],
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
