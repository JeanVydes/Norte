//! Multi-input native Gemini embeddings; usage is shown only when returned.
//!
//! ```sh
//! GEMINI_API_KEY=... GEMINI_EMBEDDING_MODEL=... cargo run --manifest-path examples/cookbook/Cargo.toml --example embeddings_gemini
//! ```

use std::error::Error;

use norte::gemini::{GeminiEmbeddings, WIRE_EMBEDDINGS};
use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::{
    EmbeddingCapabilities, EmbeddingModel, EmbeddingRequest, Modality, ModelId, ModelRef,
    ProviderId,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let model = ModelRef::new(
        ProviderId::new("google")?,
        ModelId::new(std::env::var("GEMINI_EMBEDDING_MODEL")?)?,
    );
    let profile = VendorProfile::builder()
        .provider(model.provider.clone())
        .wire(WIRE_EMBEDDINGS)
        .base_url("https://generativelanguage.googleapis.com/v1beta")
        .endpoint(Endpoint::Embedding, "models/{model}:embedContent")
        .endpoint(
            Endpoint::BatchEmbedding,
            "models/{model}:batchEmbedContents",
        )
        .auth(AuthScheme::header(
            "x-goog-api-key",
            std::env::var("GEMINI_API_KEY")?,
        ))
        .build()?;
    let capabilities = EmbeddingCapabilities::builder()
        .input(Modality::Text)
        .build()?;
    let service = ServiceBinding::builder(profile).build()?;
    let embeddings = GeminiEmbeddings::new(service.bind_reference(model.clone())?, capabilities)?;
    let request = EmbeddingRequest::text(
        model,
        [
            "a host binds the endpoint and authentication",
            "the embedding port keeps input order",
        ],
    );
    let answer = embeddings.embed(request).await?;
    for row in &answer.embeddings {
        println!("input={} dimensions={}", row.index, row.vector.len());
    }
    if let Some(tokens) = answer.usage.input_tokens {
        println!("reported input tokens={tokens}");
    } else {
        println!("usage was not reported");
    }
    Ok(())
}
