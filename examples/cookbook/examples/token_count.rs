//! Exact input counting on a structured request, without making a generation call.
//! The native Responses endpoint is a loopback fixture that reports 27; no local tokenizer runs.

use std::{env, error::Error};

use norte::http::{Endpoint, VendorProfile, WireAdapter};
use norte::openai::{OpenAiResponses, WIRE_RESPONSES};
use norte::testing::files_server::{Answer, Server};
use norte::token_count::TokenCounter;
use norte::{Capabilities, Message, ModelRef, ModelRequest};

async fn input_count(counter: &dyn TokenCounter, prompt: &[Message]) -> norte::Result<u64> {
    let request = ModelRequest::new(counter.count_model().clone(), prompt.to_vec());
    counter.count_input_tokens(&request).await
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let model = ModelRef::new("local".parse()?, env::var("NORTE_MODEL")?.parse()?);
    let server = Server::start(vec![Answer::json(r#"{"input_tokens":27}"#)]);
    let profile = VendorProfile::new(
        model.provider.clone(),
        WIRE_RESPONSES.parse()?,
        &server.base,
    )?
    .with_endpoint(Endpoint::CountTokens, "responses/input_tokens");
    let counter = OpenAiResponses::new(model, profile, Capabilities::default())?;
    let prompt = [
        Message::system("Use metric units."),
        Message::user("How far is a marathon?"),
    ];
    let count = input_count(&counter, &prompt).await?;
    assert_eq!(server.one().path(), "/responses/input_tokens");
    println!("Input tokens reported by the loopback fixture: {count}");
    Ok(())
}
