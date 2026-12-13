//! The model's public entry point against recorded native ranking responses.
#![cfg(not(target_arch = "wasm32"))]
use norte::http::Quirk;
use norte::http::ported::ranking::{HttpReranker, RankingProtocol};
use norte::http::{Endpoint, HttpClient, ServiceBinding, VendorProfile};
use norte::rerank::{RankDocument, RankInput, RankLimits, RankTruncation, RerankRequest, Reranker};
use norte::testing::files_server::{Answer, Server};
use norte::voyage::rerank::{Documents, IndexedRanking, Truncation};
use norte::{Error, ModelRef, Result};
use serde_json::{Value, json};
use std::sync::Arc;

fn request() -> RerankRequest {
    RerankRequest::new(
        RankInput::text("fruit"),
        ["pear", "apple"]
            .into_iter()
            .map(|s| RankDocument::new(RankInput::text(s)).with_id(s))
            .collect(),
    )
}
fn adapter(
    server: &Server,
    family: &str,
    wire: impl RankingProtocol + 'static,
    quirks: &[Quirk],
) -> Result<HttpReranker> {
    let reference = ModelRef::new(
        "host".parse()?,
        "arn:aws:bedrock:region::foundation-model/chosen".parse()?,
    );
    let profile = VendorProfile::builder()
        .provider(reference.provider.clone())
        .wire(family)
        .base_url(&server.base)
        .endpoint(Endpoint::Rerank, "rank")
        .quirks(quirks.iter().cloned())
        .build()?;
    let binding = ServiceBinding::builder(profile)
        .transport(Arc::new(HttpClient::new()?))
        .build()?
        .bind_reference(reference)?;
    HttpReranker::new(
        binding,
        wire,
        RankLimits::builder()
            .documents(3)
            .input_bytes(120)
            .build()?,
    )
}
#[tokio::test]
async fn native_wires_preserve_order_ids_usage_and_requested_controls() -> Result<()> {
    for (which, field) in [(0, "results"), (1, "data"), (2, "results")] {
        let body = json!({field: [{"index":1,"relevance_score":0.113}], "meta":{"billed_units":{"search_units":1.5,"input_tokens":7,"future_unit":"unchanged"},"tokens":{"input_tokens":11,"output_tokens":2.5}}, "usage":{"total_tokens":9,"future_usage":{"observed":true}}});
        let server = Server::start(vec![Answer::json(&body.to_string())]);
        let mut req = request().with_top_k(1)?;
        if which == 1 {
            req = req.with_truncation(RankTruncation::Reject);
        }
        let port = match which {
            0 => adapter(
                &server,
                "indexed",
                IndexedRanking {
                    truncation: Truncation::MaxTokens,
                    documents: Documents::Text,
                },
                &[Quirk::RankingResultsEnvelope, Quirk::RankingMeteredMetadata],
            )?,
            1 => adapter(
                &server,
                "indexed",
                IndexedRanking {
                    truncation: Truncation::Toggle,
                    documents: Documents::Text,
                },
                &[],
            )?,
            _ => adapter(
                &server,
                "indexed",
                IndexedRanking {
                    truncation: Truncation::Unavailable,
                    documents: Documents::TextOrImageUrl,
                },
                &[Quirk::RankingResultsEnvelope],
            )?,
        };
        let result = use_ranking(&port, req).await?;
        assert_eq!(result.results[0].id.as_deref(), Some("apple"));
        assert_eq!(result.results[0].score.to_bits(), 0.113_f64.to_bits());
        let usage = result.usage.expect("native usage");
        assert_eq!(usage.input_tokens, (which == 0).then_some(11));
        assert_eq!(usage.output_tokens, None);
        let sent = server.one();
        let payload: Value = serde_json::from_slice(&sent.body)?;
        assert_eq!(sent.path(), "/rank");
        assert_eq!(payload["documents"], json!(["pear", "apple"]));
        if which == 1 {
            assert_eq!(payload["top_k"], 1);
            assert_eq!(payload["truncation"], false);
            assert_eq!(usage.vendor["total_tokens"], 9);
            assert_eq!(usage.vendor["future_usage"]["observed"], true);
        } else {
            assert_eq!(payload["top_n"], 1);
        }
        if which == 0 {
            assert_eq!(usage.vendor["billed_units"]["search_units"], 1.5);
            assert_eq!(usage.vendor["billed_units"]["future_unit"], "unchanged");
            assert_eq!(usage.vendor["tokens"]["output_tokens"], 2.5);
        }
    }
    Ok(())
}
#[tokio::test]
async fn known_ranking_counters_reject_strings_instead_of_escaping_as_metadata() -> Result<()> {
    for (body, quirks) in [
        (
            r#"{"data":[{"index":0,"relevance_score":1}],"usage":{"total_tokens":"9"}}"#,
            vec![],
        ),
        (
            r#"{"results":[{"index":0,"relevance_score":1}],"meta":{"billed_units":{"search_units":"one"}}}"#,
            vec![Quirk::RankingResultsEnvelope, Quirk::RankingMeteredMetadata],
        ),
    ] {
        let server = Server::start(vec![Answer::json(body)]);
        let port = adapter(
            &server,
            "indexed",
            IndexedRanking {
                truncation: Truncation::Unavailable,
                documents: Documents::Text,
            },
            &quirks,
        )?;
        assert!(port.rerank(request()).await.is_err());
        assert_eq!(server.one().path(), "/rank");
    }
    Ok(())
}

#[tokio::test]
async fn correlation_limits_unsupported_controls_and_status_are_not_ignored() -> Result<()> {
    let server = Server::start(vec![
        Answer::json(
            r#"{"results":[{"index":0,"relevance_score":1},{"index":0,"relevance_score":0}]}"#,
        ),
        Answer::status("429 Too Many Requests"),
    ]);
    let adapter = adapter(
        &server,
        "indexed",
        IndexedRanking {
            truncation: Truncation::MaxTokens,
            documents: Documents::Text,
        },
        &[Quirk::RankingResultsEnvelope, Quirk::RankingMeteredMetadata],
    )?;
    let mut invalid = request();
    invalid.truncation = Some(RankTruncation::Reject);
    assert!(matches!(
        adapter.rerank(invalid).await,
        Err(Error::Unsupported { .. })
    ));
    let mut large = request();
    large.query = RankInput::Text("x".repeat(121));
    assert!(matches!(
        adapter.rerank(large).await,
        Err(Error::LimitExceeded { .. })
    ));
    assert!(matches!(
        adapter.rerank(request()).await,
        Err(Error::Codec(_))
    ));
    assert!(matches!(
        adapter.rerank(request()).await,
        Err(Error::Provider(_))
    ));
    Ok(())
}

#[tokio::test]
async fn bedrock_rank_traverses_pages_without_discarding_structured_documents() -> Result<()> {
    let server = Server::start(vec![
        Answer::json(r#"{"results":[{"index":1,"relevanceScore":0.6}],"nextToken":"page2"}"#),
        Answer::json(r#"{"results":[{"index":0,"relevanceScore":0.1}]}"#),
    ]);
    let mut req = request();
    req.documents[0].content = RankInput::JsonDocument(r#"{"title":"Pear","count":1}"#.into());
    let mismatched = adapter(
        &server,
        "indexed",
        norte::bedrock::rerank::AgentRanking,
        &[],
    );
    assert!(matches!(mismatched, Err(Error::InvalidInput(_))));
    let row = adapter(
        &server,
        norte::bedrock::WIRE_AGENT_RUNTIME_RERANK,
        norte::bedrock::rerank::AgentRanking,
        &[],
    )?
    .rerank(req)
    .await?;
    assert_eq!(row.results[0].id.as_deref(), Some("apple"));
    let sent = server.recorded();
    let first: Value = serde_json::from_slice(&sent[0].body)?;
    assert_eq!(
        first["sources"][0]["inlineDocumentSource"]["jsonDocument"]["count"],
        1
    );
    assert_eq!(first["queries"][0]["type"], "TEXT");
    let next: Value = serde_json::from_slice(&sent[1].body)?;
    assert_eq!(next["nextToken"], "page2");
    Ok(())
}

#[tokio::test]
async fn jina_visual_source_uses_the_document_payload_not_an_http_fetch() -> Result<()> {
    use norte::{MediaKind, MediaPart, MediaSource, MimeType};
    let server = Server::start(vec![Answer::json(
        r#"{"results":[{"index":0,"relevance_score":0.9}]}"#,
    )]);
    let mut req = request();
    req = req.with_top_k(1)?;
    req.documents[0].content = RankInput::Image(Box::new(MediaPart::new(
        MediaKind::Image,
        MediaSource::Url("https://media.example/content".into()),
        MimeType::new("image/png")?,
    )));
    adapter(
        &server,
        "indexed",
        IndexedRanking {
            truncation: Truncation::Unavailable,
            documents: Documents::TextOrImageUrl,
        },
        &[Quirk::RankingResultsEnvelope],
    )?
    .rerank(req)
    .await?;
    let payload: Value = serde_json::from_slice(&server.one().body)?;
    assert_eq!(
        payload["documents"][0],
        json!({"image":"https://media.example/content"})
    );
    Ok(())
}

async fn use_ranking(
    port: &dyn Reranker,
    request: RerankRequest,
) -> Result<norte::rerank::RerankResponse> {
    port.rerank(request).await
}

#[tokio::test]
async fn independent_non_http_port_uses_the_same_caller_without_registration() -> Result<()> {
    use norte::rerank::{RankedDocument, RerankResponse};
    struct Local(ModelRef);
    #[async_trait::async_trait]
    impl Reranker for Local {
        fn reference(&self) -> &ModelRef {
            &self.0
        }
        async fn rerank(&self, req: RerankRequest) -> Result<RerankResponse> {
            Ok(RerankResponse {
                request_id: None,
                results: req
                    .documents
                    .into_iter()
                    .enumerate()
                    .map(|(index, d)| RankedDocument {
                        index,
                        id: d.id,
                        score: 0.5,
                    })
                    .collect(),
                usage: None,
            })
        }
    }
    let port = Local(ModelRef::new(
        "custom-local".parse()?,
        "local-ranker".parse()?,
    ));
    assert_eq!(
        use_ranking(&port, request()).await?.results[0]
            .id
            .as_deref(),
        Some("pear")
    );
    Ok(())
}
