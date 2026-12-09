//! Embeddings: turning content into vectors, with no conversation at all.
//!
//! An embedding is not a chat turn. There is no history, no stream and no tool
//! call: the input is a batch of content, the output is one vector per input
//! plus the usage the provider reported. That is why it is its own port,
//! `EmbeddingModel`, and not a special case of `Model`.
//!
//! This example uses ordinary float vectors and leaves their width to the model.
//! Configure a compatible Embeddings endpoint as described in the cookbook README.

use std::{env, error::Error};

use norte::http::{AuthScheme, VendorProfile, WireAdapter};
use norte::openai::{OpenAiEmbeddings, WIRE_EMBEDDINGS, openai_endpoints};
use norte::{
    EmbeddingCapabilities, EmbeddingModel, EmbeddingRequest, Modality, ModalityLimits, ModelRef,
    Part,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let mut capabilities = EmbeddingCapabilities::default();
    capabilities
        .modalities
        .allow_input(Modality::Text, ModalityLimits::default());
    let reference = ModelRef::new("deployment".parse()?, env::var("NORTE_MODEL")?.parse()?);
    let profile = VendorProfile::new(
        reference.provider.clone(),
        WIRE_EMBEDDINGS.parse()?,
        &env::var("NORTE_BASE_URL")?,
    )?
    .with_endpoints(openai_endpoints())
    .with_auth(AuthScheme::bearer(env::var("NORTE_API_KEY")?));
    let model = <OpenAiEmbeddings as WireAdapter>::new(reference, profile, capabilities)?;
    let inputs = vec![
        vec![Part::text("a prompt cache keeps a shared prefix warm")],
        vec![Part::text(
            "the provider re-reads the prefix on every request",
        )],
        vec![Part::text("a tool loop is several requests, not one")],
    ];
    let request = EmbeddingRequest::new(model.reference().clone(), inputs);

    let answer = model.embed(request).await?;

    println!(
        "{} vector(s) of width {:?} from {}",
        answer.embeddings.len(),
        answer.embeddings.first().map(|entry| entry.vector.len()),
        answer.model
    );
    for entry in &answer.embeddings {
        // The vector is long; the first few numbers are what a reader needs.
        let head: Vec<String> = entry
            .vector
            .iter()
            .take(4)
            .map(|value| format!("{value:.4}"))
            .collect();
        println!("  [{}] {} …", entry.index, head.join(", "));
    }
    println!(
        "input tokens: {}",
        answer
            .usage
            .input_tokens
            .map_or_else(|| "not reported".to_owned(), |tokens| tokens.to_string())
    );
    Ok(())
}
