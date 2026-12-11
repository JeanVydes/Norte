//! Embeddings: turning content into vectors, with no conversation at all.
//!
//! An embedding is not a chat turn. There is no history, no stream and no tool
//! call: the input is a batch of content, the output is one vector per input
//! plus the usage the provider reported. That is why it is its own port,
//! `EmbeddingModel`, and not a special case of `Model`.
//!
//! The adapter decodes the vendor's answer into floats whatever the wire
//! encoded them as, and orders the vectors by the index the vendor reported, so
//! `answer.get(i)` is the vector of `inputs[i]`. The encoding format is offered
//! only if the model's capabilities declare it.
//!
//! ```sh
//! cargo run -p norte-cookbook --example embeddings
//! ```

use std::error::Error;

use norte::http::{AuthScheme, VendorProfile, WireAdapter};
use norte::openai::{OpenAiEmbeddings, WIRE_EMBEDDINGS};
use norte::{
    EmbeddingCapabilities, EmbeddingModel, EmbeddingRequest, EncodingFormat, Modality,
    ModalityLimits, Part,
};

/// The endpoint, provider, model and key, spelled out so the file runs as it
/// is. Nothing is read from the environment. Replace the key with a real one,
/// or the provider answers with an authentication error.
const PROVIDER: &str = "openrouter";
const MODEL: &str = "openai/text-embedding-3-small";
const ENDPOINT: &str = "https://openrouter.ai/api/v1";
const API_KEY: &str = "sk-or-REPLACE_ME";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    // What this model can do, declared by the host from whatever source it
    // trusts. Text in, a fixed width out, and a width the request may choose.
    let mut capabilities = EmbeddingCapabilities::default();
    capabilities
        .modalities
        .allow_input(Modality::Text, ModalityLimits::default());
    capabilities.max_batch = Some(64);
    capabilities.supports_dimensions = true;
    capabilities.dimensions = Some(1536);
    capabilities.encoding_formats.insert(EncodingFormat::Base64);

    // The vendor is data, not a preset: where to send requests, how to
    // authenticate them and which wire to speak are the host's to choose, so
    // the same adapter reaches OpenAI, a router or a gateway.
    let profile = VendorProfile::new(PROVIDER.parse()?, WIRE_EMBEDDINGS.parse()?, ENDPOINT)?
        .with_endpoints(norte::openai::presets::openai_embeddings_preset()?.endpoints())
        .with_auth(AuthScheme::bearer(API_KEY));
    let model = <OpenAiEmbeddings as WireAdapter>::new(
        format!("{PROVIDER}/{MODEL}").parse()?,
        profile,
        capabilities,
    )?;

    let inputs = vec![
        vec![Part::text("a prompt cache keeps a shared prefix warm")],
        vec![Part::text(
            "the provider re-reads the prefix on every request",
        )],
        vec![Part::text("a tool loop is several requests, not one")],
    ];
    let request = EmbeddingRequest::new(model.reference().clone(), inputs)
        // Only because the capabilities above declare a width is choosable.
        .with_dimensions(256)
        // Only because they declare base64; float is the default.
        .with_encoding_format(EncodingFormat::Base64);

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
