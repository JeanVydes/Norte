//! A host-defined indexed ranking protocol plugged into Norte's HTTP port.
//!
//! This example uses a deployment whose JSON contract is `data[{index,
//! relevance_score}]`. Adapt the local DTOs and encoder to the deployment's
//! published protocol; do not use its provider name to change codec behavior.
//!
//! ```sh
//! RANKING_API_KEY=... RANKING_MODEL=... RANKING_BASE_URL=https://rank.example/v1 \\
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example rerank_custom
//! ```

use std::error::Error;

use norte::http::ported::ranking::{HttpReranker, RankExchange, RankingProtocol};
use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::rerank::{
    RankDocument, RankInput, RankLimits, RerankRequest, RerankResponse, Reranker, correlate,
};
use norte::{Error as NorteError, ModelId, ModelRef, ProviderId, Result as NorteResult};
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
struct Request<'a> {
    model: &'a str,
    query: &'a str,
    documents: Vec<&'a str>,
    top_k: Option<usize>,
}

#[derive(Deserialize)]
struct Response {
    data: Vec<Row>,
}

#[derive(Deserialize)]
struct Row {
    index: usize,
    relevance_score: f64,
}

struct HostIndexedRanking;

#[async_trait::async_trait]
impl RankingProtocol for HostIndexedRanking {
    async fn rank(
        &self,
        exchange: &RankExchange,
        request: &RerankRequest,
    ) -> NorteResult<RerankResponse> {
        let RankInput::Text(query) = &request.query else {
            return Err(NorteError::InvalidInput(
                "the host ranking wire accepts text queries".into(),
            ));
        };
        if request
            .documents
            .iter()
            .any(|document| !matches!(document.content, RankInput::Text(_)))
        {
            return Err(NorteError::InvalidInput(
                "the host ranking wire accepts text documents".into(),
            ));
        }
        let body = Request {
            model: exchange.model().model.as_str(),
            query,
            documents: request
                .documents
                .iter()
                .filter_map(|document| match &document.content {
                    RankInput::Text(text) => Some(text.as_str()),
                    RankInput::JsonDocument(_) | RankInput::Image(_) => None,
                })
                .collect(),
            top_k: request.top_k.map(std::num::NonZeroUsize::get),
        };
        let answer: Response = exchange.post(&body).await?;
        Ok(RerankResponse {
            request_id: None,
            results: correlate(
                answer
                    .data
                    .into_iter()
                    .map(|row| (row.index, row.relevance_score)),
                request,
            )?,
            usage: None,
        })
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let model = ModelRef::new(
        ProviderId::new("acme-search")?,
        ModelId::new(std::env::var("RANKING_MODEL")?)?,
    );
    let profile = VendorProfile::builder()
        .provider(model.provider.clone())
        .wire("acme.indexed-ranking")
        .base_url(std::env::var("RANKING_BASE_URL")?)
        .endpoint(Endpoint::Rerank, "rerank")
        .auth(AuthScheme::bearer(std::env::var("RANKING_API_KEY")?))
        .build()?;
    let service = ServiceBinding::builder(profile).build()?;
    let reranker = HttpReranker::new(
        service.bind_reference(model)?,
        HostIndexedRanking,
        RankLimits::builder()
            .documents(100)
            .input_bytes(256 * 1024)
            .build()?,
    )?;
    let request = RerankRequest::new(
        RankInput::text("Which result explains external protocol support?"),
        vec![
            RankDocument::new(RankInput::text(
                "A host can implement a RankingProtocol without editing Norte.",
            ))
            .with_id("extension"),
            RankDocument::new(RankInput::text(
                "A response score remains on the native provider scale.",
            ))
            .with_id("scores"),
        ],
    )
    .with_top_k(1)?;
    let answer = reranker.rerank(request).await?;
    for row in answer.results {
        println!(
            "index={} id={:?} native_score={}",
            row.index, row.id, row.score
        );
    }
    Ok(())
}
