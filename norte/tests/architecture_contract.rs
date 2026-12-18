//! An out-of-crate protocol runs through the public port with no built-in vendor enabled.

#![cfg(all(feature = "http", feature = "testing", not(target_family = "wasm")))]

use norte::http::ported::ranking::{HttpReranker, RankExchange, RankingProtocol};
use norte::http::{Endpoint, HttpClient, ServiceBinding, VendorProfile};
use norte::rerank::{
    RankDocument, RankInput, RankLimits, RerankRequest, RerankResponse, Reranker, correlate,
};
use norte::testing::files_server::{Answer, Server};
use norte::{Error, ModelRef, Result};
use std::sync::Arc;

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
    let model: ModelRef = ModelRef::new("arbitrary-tenant".parse()?, "arbitrary-model".parse()?);
    let profile = VendorProfile::builder()
        .provider(model.provider.clone())
        .wire("host.format")
        .base_url(&origin.base)
        .endpoint(Endpoint::Rerank, "tenant/relevance")
        .build()?;
    let binding = ServiceBinding::builder(profile)
        .transport(Arc::new(HttpClient::new()?))
        .build()?
        .bind_reference(model)?;
    let port = HttpReranker::new(
        binding,
        HostProtocol,
        RankLimits::builder().documents(1).input_bytes(64).build()?,
    )?;
    let caller: &dyn Reranker = &port;
    let ranked = caller
        .rerank(RerankRequest::new(
            RankInput::text("fruit"),
            vec![RankDocument::new(RankInput::text("pear")).with_id("item")],
        ))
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
