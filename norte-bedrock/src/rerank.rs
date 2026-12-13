//! Agent Runtime wire; the control plane and Converse endpoints do not serve rerank.
use norte_core::rerank::correlate;
use norte_core::rerank::{RankInput, RerankRequest, RerankResponse};
use norte_core::{Error, Result, WireFamily};
use norte_http::ported::ranking::{RankExchange, RankingProtocol};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
const MAX_SOURCES: usize = 1000;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Body<'a> {
    queries: [Query<'a>; 1],
    sources: Vec<Source<'a>>,
    reranking_configuration: Algorithm<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_token: Option<String>,
}
#[derive(Serialize)]
struct Text<'a> {
    text: &'a str,
}
#[derive(Serialize)]
#[serde(tag = "type")]
enum Query<'a> {
    #[serde(rename = "TEXT")]
    Text {
        #[serde(rename = "textQuery")]
        text: Text<'a>,
    },
}
#[derive(Serialize)]
#[serde(tag = "type")]
enum Source<'a> {
    #[serde(rename = "INLINE")]
    Inline {
        #[serde(rename = "inlineDocumentSource")]
        document: Document<'a>,
    },
}
#[derive(Serialize)]
#[serde(tag = "type")]
enum Document<'a> {
    #[serde(rename = "TEXT")]
    Text {
        #[serde(rename = "textDocument")]
        document: Text<'a>,
    },
    #[serde(rename = "JSON")]
    Json {
        #[serde(rename = "jsonDocument")]
        document: serde_json::Map<String, Value>,
    },
}
#[derive(Serialize)]
#[serde(tag = "type")]
enum Algorithm<'a> {
    #[serde(rename = "BEDROCK_RERANKING_MODEL")]
    Model {
        #[serde(rename = "bedrockRerankingConfiguration")]
        config: Config<'a>,
    },
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Config<'a> {
    model_configuration: Model<'a>,
    number_of_results: usize,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Model<'a> {
    model_arn: &'a str,
}
fn body<'a>(model: &'a RankExchange, request: &'a RerankRequest) -> Result<Body<'a>> {
    let unavailable = |what: &str| Error::Unsupported {
        what: what.into(),
        provider: model.model().provider.clone(),
    };
    if request.documents.len() > MAX_SOURCES {
        return Err(Error::LimitExceeded {
            what: "Bedrock rerank sources".into(),
            limit: MAX_SOURCES,
        });
    }
    if request.truncation.is_some() {
        return Err(unavailable("Bedrock rerank truncation control"));
    }
    let RankInput::Text(query) = &request.query else {
        return Err(unavailable("non-text Bedrock query"));
    };
    let arn = model.model().model.as_str();
    if !arn.starts_with("arn:") {
        return Err(Error::InvalidInput(
            "Bedrock rerank requires a model ARN".into(),
        ));
    }
    let sources = request
        .documents
        .iter()
        .map(|d| {
            Ok(Source::Inline {
                document: match &d.content {
                    RankInput::Text(s) => Document::Text {
                        document: Text { text: s },
                    },
                    RankInput::JsonDocument(raw) => Document::Json {
                        document: serde_json::from_str(raw)?,
                    },
                    RankInput::Image(_) => return Err(unavailable("image ranking content")),
                },
            })
        })
        .collect::<Result<_>>()?;
    Ok(Body {
        queries: [Query::Text {
            text: Text { text: query },
        }],
        sources,
        reranking_configuration: Algorithm::Model {
            config: Config {
                model_configuration: Model { model_arn: arn },
                number_of_results: request
                    .top_k
                    .map_or(request.documents.len(), std::num::NonZeroUsize::get),
            },
        },
        next_token: None,
    })
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    results: Vec<ResultRow>,
    next_token: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResultRow {
    index: usize,
    relevance_score: f64,
}

/// Native paged Agent Runtime ranking protocol.
pub struct AgentRanking;
#[async_trait::async_trait]
impl RankingProtocol for AgentRanking {
    fn supports_wire_family(&self, family: &WireFamily) -> bool {
        family.matches_any(&[crate::WIRE_AGENT_RUNTIME_RERANK])
    }

    async fn rank(&self, model: &RankExchange, request: &RerankRequest) -> Result<RerankResponse> {
        let mut body = body(model, request)?;
        let mut rows = Vec::new();
        let mut seen = BTreeSet::new();
        let expected = request
            .top_k
            .map_or(request.documents.len(), std::num::NonZeroUsize::get);
        loop {
            let page: Page = model.post(&body).await?;
            if rows.len().saturating_add(page.results.len()) > expected {
                return Err(Error::Codec(
                    "Bedrock returned an excess ranking page".into(),
                ));
            }
            rows.extend(
                page.results
                    .into_iter()
                    .map(|r| (r.index, r.relevance_score)),
            );
            let Some(token) = page.next_token else {
                break;
            };
            if token.is_empty()
                || token.len() > 2048
                || token.chars().any(char::is_whitespace)
                || rows.len() >= expected
                || seen.len() >= 1000
                || !seen.insert(token.clone())
            {
                return Err(Error::Codec("invalid Bedrock ranking continuation".into()));
            }
            body.next_token = Some(token);
        }
        Ok(RerankResponse {
            request_id: None,
            results: correlate(rows.into_iter(), request)?,
            usage: None,
        })
    }
}
