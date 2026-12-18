//! One OpenAI Realtime WebSocket session using the neutral session owner.
//!
//! ```sh
//! OPENAI_API_KEY=... REALTIME_MODEL=... cargo run --manifest-path examples/cookbook/Cargo.toml --example realtime_openai
//! ```
//!
//! The host owns input, response deadlines and any tool execution. Local
//! shutdown closes the connection; it does not claim remote cancellation.

use std::{error::Error, time::Duration};

use norte::ModelRef;
use norte::http::duplex::session::{SessionLimits, SocketConnector};
use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::realtime::{
    LiveOutput, RealtimeCommand, RealtimeConfig, RealtimeConnector, RealtimeEvent,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let model = ModelRef::new(
        "openai".parse()?,
        std::env::var("REALTIME_MODEL")?.parse()?,
    );
    let profile = VendorProfile::builder()
        .provider(model.provider.clone())
        .wire("openai.realtime")
        .base_url("https://api.openai.com/v1")
        .endpoint(Endpoint::Realtime, "realtime")
        .auth(AuthScheme::bearer(std::env::var("OPENAI_API_KEY")?))
        .build()?;
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_reference(model)?;
    let connector = SocketConnector::new(
        norte::openai::realtime::SessionEvents,
        binding,
        SessionLimits::default(),
    );
    let mut config = RealtimeConfig::new(LiveOutput::Text);
    config.instructions = Some("Answer briefly. This is a cookbook request.".into());
    let mut session = connector.open(&config).await?;
    let setup = tokio::time::timeout(Duration::from_secs(30), session.receive())
        .await??
        .ok_or("the service closed before session setup completed")?;
    println!(
        "session setup acknowledged with {} event(s)",
        setup.events.len()
    );
    let sender = session.sender();
    sender.try_send(RealtimeCommand::Text(
        "Say one short sentence about streaming APIs.".into(),
    ))?;
    sender.try_send(RealtimeCommand::Respond)?;

    for _ in 0..64 {
        let frame = tokio::time::timeout(Duration::from_secs(30), session.receive())
            .await??
            .ok_or("the realtime connection closed during the response")?;
        let mut finished = false;
        for event in frame.events {
            match event {
                RealtimeEvent::Text(text) => print!("{text}"),
                RealtimeEvent::ResponseEnded(status) => {
                    println!("\nresponse ended: {status:?}");
                    finished = true;
                }
                RealtimeEvent::Usage(usage) => {
                    println!("\nprovider usage: {usage:?}");
                }
                RealtimeEvent::ProviderError { code, .. } => {
                    return Err(format!("provider error code: {code:?}").into());
                }
                RealtimeEvent::Transcript(_)
                | RealtimeEvent::Audio { .. }
                | RealtimeEvent::SpeechStarted
                | RealtimeEvent::Interrupted
                | RealtimeEvent::ToolCall { .. }
                | RealtimeEvent::Resume(_)
                | RealtimeEvent::GoAway
                | RealtimeEvent::Native(_) => {}
            }
        }
        if finished {
            break;
        }
    }
    session.shutdown().await;
    Ok(())
}
