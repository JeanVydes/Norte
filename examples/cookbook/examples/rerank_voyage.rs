//! Native indexed reranking through Voyage's `data` envelope.
//!
//! ```sh
//! VOYAGE_API_KEY=... VOYAGE_MODEL=... cargo run --manifest-path examples/cookbook/Cargo.toml --example rerank_voyage
//! ```

use std::error::Error;

use norte::http::ported::ranking::HttpReranker;
use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::rerank::{RankDocument, RankInput, RankLimits, RankTruncation, RerankRequest, Reranker};
use norte::voyage::rerank::{Documents, IndexedRanking, Truncation};
use norte::{ModelId, ModelRef, ProviderId};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let model = ModelRef::new(
        ProviderId::new("voyage")?,
        ModelId::new(std::env::var("VOYAGE_MODEL")?)?,
    );
    let profile = VendorProfile::builder()
        .provider(model.provider.clone())
        .wire("voyage.rerank")
        .base_url("https://api.voyageai.com/v1")
        .endpoint(Endpoint::Rerank, "rerank")
        .auth(AuthScheme::bearer(std::env::var("VOYAGE_API_KEY")?))
        .build()?;
    let service = ServiceBinding::builder(profile).build()?;
    let reranker = HttpReranker::new(
        service.bind_reference(model)?,
        IndexedRanking {
            truncation: Truncation::MaxTokens,
            documents: Documents::Text,
        },
        RankLimits::builder()
            .documents(100)
            .input_bytes(256 * 1024)
            .build()?,
    )?;

    let request = RerankRequest::new(
        RankInput::text("Which document describes local file streaming?"),
        [
            ("streaming", "A file body can be consumed incrementally."),
            ("auth", "Credentials are supplied by the host."),
            ("ranking", "Scores preserve the provider's relevance scale."),
        ]
        .into_iter()
        .map(|(id, text)| RankDocument::new(RankInput::text(text)).with_id(id))
        .collect(),
    )
    .with_top_k(2)?
    .with_truncation(RankTruncation::DocumentTokens(
        std::num::NonZeroU32::new(512).ok_or("non-zero document token limit")?,
    ));

    let answer = reranker.rerank(request).await?;
    for row in &answer.results {
        println!(
            "index={} id={:?} native_score={}",
            row.index, row.id, row.score
        );
    }
    if let Some(usage) = answer.usage {
        println!("input_tokens={:?}", usage.input_tokens);
    } else {
        println!("usage was not reported");
    }
    Ok(())
}
