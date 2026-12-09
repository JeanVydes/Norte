//! JSON boundary for ranking requests and responses.
#[derive(Clone, Copy)]
/// Native document truncation control on an indexed JSON ranking wire.
pub enum Truncation {
    /// Boolean truncation setting.
    Toggle,
    /// Per-document token cap.
    MaxTokens,
    /// No per-request truncation control.
    Unavailable,
}
use norte_core::rerank::{RankInput, RankTruncation, RerankRequest, RerankResponse, correlate};
use norte_core::{Error, MediaSource, ModelRef, Result};
mod usage;
use serde::{Deserialize, Serialize};
use std::num::{NonZeroU32, NonZeroUsize};
use usage::{IndexedUsage, Metered};
#[derive(Serialize)]
struct Body<'a> {
    model: &'a str,
    query: &'a str,
    documents: Vec<Document<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    top_k: Option<NonZeroUsize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    top_n: Option<NonZeroUsize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens_per_doc: Option<NonZeroU32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    truncation: Option<bool>,
}
#[derive(Serialize)]
#[serde(untagged)]
enum Document<'a> {
    Text(&'a str),
    Visual { image: &'a str },
}
fn encode<'a>(
    wire: &IndexedRanking,
    model: &'a ModelRef,
    r: &'a RerankRequest,
    alternate: bool,
) -> Result<Body<'a>> {
    let unsupported = |what: &str| Error::Unsupported {
        what: what.into(),
        provider: model.provider.clone(),
    };
    let RankInput::Text(query) = &r.query else {
        return Err(unsupported("non-text ranking query"));
    };
    let documents = r
        .documents
        .iter()
        .map(|d| match &d.content {
            RankInput::Text(s) => Ok(Document::Text(s)),
            RankInput::Image(part) if matches!(wire.documents, Documents::TextOrImageUrl) => {
                let MediaSource::Url(s) = &part.source else {
                    return Err(unsupported("visual ranking source"));
                };
                if !url::Url::parse(s).is_ok_and(|u| {
                    u.scheme() == "https"
                        && u.host_str().is_some()
                        && u.username().is_empty()
                        && u.password().is_none()
                }) {
                    return Err(Error::InvalidInput(
                        "expected HTTPS image locator without credentials".into(),
                    ));
                }
                Ok(Document::Visual { image: s })
            }
            _ => Err(unsupported("ranking document modality")),
        })
        .collect::<Result<_>>()?;
    let (max_tokens_per_doc, truncation) = match (wire.truncation, r.truncation) {
        (_, None) => (None, None),
        (Truncation::Toggle, Some(p @ (RankTruncation::Allow | RankTruncation::Reject))) => {
            (None, Some(p == RankTruncation::Allow))
        }
        (Truncation::MaxTokens, Some(RankTruncation::DocumentTokens(n))) => (Some(n), None),
        _ => return Err(unsupported("requested truncation control")),
    };
    let (top_k, top_n) = if alternate {
        (None, r.top_k)
    } else {
        (r.top_k, None)
    };
    Ok(Body {
        model: model.model.as_str(),
        query,
        documents,
        top_k,
        top_n,
        max_tokens_per_doc,
        truncation,
    })
}
#[derive(Deserialize)]
struct Row {
    index: usize,
    relevance_score: f64,
}
#[derive(Deserialize)]
struct Reply {
    id: Option<String>,
    data: Option<Vec<Row>>,
    results: Option<Vec<Row>>,
    usage: Option<IndexedUsage>,
    meta: Option<Metered>,
}
fn decode(
    reply: Reply,
    r: &RerankRequest,
    alternate: bool,
    metered: bool,
) -> Result<RerankResponse> {
    let rows = if alternate { reply.results } else { reply.data }
        .ok_or_else(|| Error::Codec("missing native result array".into()))?;
    let results = correlate(rows.into_iter().map(|r| (r.index, r.relevance_score)), r)?;
    let usage = if metered {
        reply.meta.map(Metered::normalize).transpose()?.flatten()
    } else {
        reply.usage.map(Into::into)
    };
    Ok(RerankResponse {
        request_id: reply.id,
        results,
        usage,
    })
}
/// Native document shapes the bound endpoint explicitly accepts.
#[derive(Clone, Copy)]
pub enum Documents {
    /// Text candidates only.
    Text,
    /// Text and HTTPS image references.
    TextOrImageUrl,
}
/// Indexed JSON ranking protocol. A profile declares envelope and usage
/// deviations; model/endpoint-supported document and truncation controls are
/// supplied by the host. No commercial identity participates in dispatch.
pub struct IndexedRanking {
    /// The truncation control accepted by the native wire.
    pub truncation: Truncation,
    /// Accepted document representations.
    pub documents: Documents,
}
#[async_trait::async_trait]
impl norte_http::ported::ranking::RankingProtocol for IndexedRanking {
    fn supports_quirk(&self, q: &norte_http::Quirk) -> bool {
        matches!(
            q,
            norte_http::Quirk::RankingResultsEnvelope | norte_http::Quirk::RankingMeteredMetadata
        )
    }
    async fn rank(
        &self,
        e: &norte_http::ported::ranking::RankExchange,
        r: &RerankRequest,
    ) -> Result<RerankResponse> {
        let results = e
            .quirks()
            .contains(&norte_http::Quirk::RankingResultsEnvelope);
        let payload = encode(self, e.model(), r, results)?;
        let reply: Reply = e.post(&payload).await?;
        decode(
            reply,
            r,
            results,
            e.quirks()
                .contains(&norte_http::Quirk::RankingMeteredMetadata),
        )
    }
}
