//! An out-of-crate protocol runs through the public port with no built-in vendor enabled.

#![cfg(all(feature = "http", feature = "testing", not(target_family = "wasm")))]

use norte::http::ported::ranking::{HttpReranker, RankExchange, RankingProtocol};
use norte::http::{Endpoint, HttpClient, VendorProfile};
use norte::rerank::{
    RankDocument, RankInput, RankLimits, RerankRequest, RerankResponse, Reranker, correlate,
};
use norte::testing::files_server::{Answer, Server};
use norte::{Error, ModelRef, Result};
use std::{num::NonZeroUsize, sync::Arc};

struct HostProtocol;

#[derive(serde::Serialize, serde::Deserialize, Debug, PartialEq)]
struct Payload<'a> {
    query: &'a str,
    candidates: Vec<&'a str>,
}

fn text(input: &RankInput) -> Result<&str> {
    match input {
        RankInput::Text(s) => Ok(s),
        _ => Err(Error::InvalidInput("fixture expects text".into())),
    }
}

#[async_trait::async_trait]
impl RankingProtocol for HostProtocol {
    async fn rank(
        &self,
        exchange: &RankExchange,
        request: &RerankRequest,
    ) -> Result<RerankResponse> {
        let payload = Payload {
            query: text(&request.query)?,
            candidates: request
                .documents
                .iter()
                .map(|d| text(&d.content))
                .collect::<Result<_>>()?,
        };
        // This host's protocol returns an ordered array of (index, score) pairs.
        let rows: Vec<(usize, f64)> = exchange.post(&payload).await?;
        Ok(RerankResponse {
            request_id: None,
            results: correlate(rows.into_iter(), request)?,
            usage: None,
        })
    }
}

#[tokio::test]
async fn custom_profile_and_wire_need_no_vendor_or_protocol_registration() -> Result<()> {
    let origin = Server::start(vec![Answer::json("[[0,5.0]]")]);
    let model: ModelRef = "arbitrary-tenant/arbitrary-model".parse()?;
    let profile = VendorProfile::new(model.provider.clone(), "host.format".parse()?, &origin.base)?
        .with_endpoint(Endpoint::Rerank, "tenant/relevance");
    let port = HttpReranker::new(
        model,
        profile,
        HostProtocol,
        RankLimits {
            documents: NonZeroUsize::MIN,
            input_bytes: NonZeroUsize::new(64).expect("nonzero limit"),
        },
        Arc::new(HttpClient::new()?),
    )?;
    let caller: &dyn Reranker = &port;
    let ranked = caller
        .rerank(RerankRequest {
            query: RankInput::Text("fruit".into()),
            documents: vec![RankDocument {
                id: Some("item".into()),
                content: RankInput::Text("pear".into()),
            }],
            top_k: None,
            truncation: None,
        })
        .await?;
    let sent = origin.one();
    assert_eq!((sent.method(), sent.path()), ("POST", "/tenant/relevance"));
    assert_eq!(
        serde_json::from_slice::<Payload<'_>>(&sent.body)?,
        Payload {
            query: "fruit",
            candidates: vec!["pear"]
        }
    );
    assert_eq!(
        ranked.results.first().and_then(|r| r.id.as_deref()),
        Some("item")
    );
    Ok(())
}
