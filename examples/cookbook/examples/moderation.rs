//! Moderation returns evidence, not a block/allow action.
//! A local HTTP peer returns one native category verdict but no global verdict.

use norte::ModelRef;
use norte::http::ported::binding::JsonBinding;
use norte::http::{Endpoint, HttpClient, Quirk, VendorProfile};
use norte::moderation::{ModerationInput, ModerationResponse, Moderator};
use norte::openai::moderation::OpenAiModerator;
use norte::testing::files_server::{Answer, Server};
use std::{env, error::Error, num::NonZeroUsize, sync::Arc};

async fn assess(port: &dyn Moderator, text: String) -> norte::Result<ModerationResponse> {
    port.moderate(ModerationInput::Texts(vec![text])).await
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let model = ModelRef::new("local".parse()?, env::var("NORTE_MODEL")?.parse()?);
    let reply = serde_json::json!({
        "id":"fixture-row","model":model.model.as_str(),
        "results":[{"categories":{"fixture/category":false},"category_scores":{"fixture/category":0.13}}]
    });
    let server = Server::start(vec![Answer::json(&reply.to_string())]);
    let profile = VendorProfile::new(model.provider.clone(), "moderation".parse()?, &server.base)?
        .with_endpoint(Endpoint::Moderation, "moderations")
        .with_quirk(Quirk::ModerationCategoryVerdictsOnly);
    let binding = JsonBinding::new(
        model,
        profile,
        Arc::new(HttpClient::new()?),
        NonZeroUsize::new(4096).unwrap(),
    )?;
    let port = OpenAiModerator::text_only(binding)?;
    let response = assess(&port, "A public library opens on Monday.".into()).await?;
    for item in response.results {
        match item.flagged {
            Some(flagged) => println!("Reported overall verdict: {flagged}"),
            None => println!("No overall verdict reported"),
        }
        for (category, flagged) in item.categories {
            println!("{category}: flagged={flagged}");
        }
    }
    assert_eq!(server.one().path(), "/moderations");
    Ok(())
}
