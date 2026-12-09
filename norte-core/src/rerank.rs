//! Native ranking relative to a query. Scores are provider values, not probabilities.
use crate::{Error, MediaPart, ModelRef, Result, Usage};
use std::{
    collections::BTreeSet,
    num::{NonZeroU32, NonZeroUsize},
};

/// A document or query in its original modality. Text can carry host-authored
/// structured documents, e.g. YAML, without the SDK rewriting their contents.
#[derive(Clone)]
pub enum RankInput {
    /// Text as authored by the host.
    Text(String),
    /// A serialized JSON object preserved as a structured document by supporting wires.
    JsonDocument(String),
    /// A visual document; a port must reject unsupported media sources.
    Image(Box<MediaPart>),
}

/// One independently addressable candidate.
#[derive(Clone)]
pub struct RankDocument {
    /// Host correlation id, never used as a provider id or sent in its place.
    pub id: Option<String>,
    /// The candidate's content.
    pub content: RankInput,
}

/// Truncation behavior. Omitting the field accepts the selected wire's default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RankTruncation {
    /// Reject inputs beyond the provider context.
    Reject,
    /// Permit automatic truncation to the provider context.
    Allow,
    /// Limit each document to this many tokens at the provider.
    DocumentTokens(NonZeroU32),
}

/// A ranking request. Document position is stable even when the response is sorted.
pub struct RerankRequest {
    /// The input used to score all documents.
    pub query: RankInput,
    /// The candidates, in submission order.
    pub documents: Vec<RankDocument>,
    /// Number of ranked candidates requested; absent means all.
    pub top_k: Option<NonZeroUsize>,
    /// Truncation policy when the host overrides provider defaults.
    pub truncation: Option<RankTruncation>,
}

/// Local aggregate admission limits, independent of the model's token limit.
#[derive(Clone, Copy, Debug)]
pub struct RankLimits {
    /// Maximum submitted candidates.
    pub documents: NonZeroUsize,
    /// Maximum total source bytes, including the query and caller ids.
    pub input_bytes: NonZeroUsize,
}

impl RankInput {
    fn validate_len(&self) -> Result<usize> {
        use crate::{MediaKind, MediaSource};
        match self {
            Self::JsonDocument(s) => Ok(s.len()),
            Self::Text(s) if !s.trim().is_empty() => Ok(s.len()),
            Self::Text(_) => Err(Error::InvalidInput("empty ranking text".into())),
            Self::Image(part) if part.kind == MediaKind::Image => match &part.source {
                MediaSource::Url(s) => Ok(s.len()),
                MediaSource::Inline(b) => Ok(b.len()),
                MediaSource::Blob(_) => Ok(std::mem::size_of::<crate::BlobId>()),
                MediaSource::ProviderFile(f) => Ok(f
                    .reference
                    .id
                    .len()
                    .saturating_add(f.reference.inference_uri.as_ref().map_or(0, String::len))),
            },
            Self::Image(_) => Err(Error::InvalidInput(
                "ranking image has a different media kind".into(),
            )),
        }
    }
}

impl RankLimits {
    /// Enforce local byte and item budgets before encoding or sending. Host ids
    /// must correlate uniquely and a requested top-k cannot exceed the input.
    ///
    /// # Errors
    ///
    /// Returns an input or limit error without performing I/O.
    pub fn check(self, request: &RerankRequest) -> Result<()> {
        let count = request.documents.len();
        if count > self.documents.get() {
            return Err(Error::LimitExceeded {
                what: "rerank documents".into(),
                limit: self.documents.get(),
            });
        }
        if count == 0 || request.top_k.is_some_and(|n| n.get() > count) {
            return Err(Error::InvalidInput(
                "invalid number of rerank candidates".into(),
            ));
        }
        let mut bytes = request.query.validate_len()?;
        let mut ids = BTreeSet::new();
        for doc in &request.documents {
            bytes = bytes.saturating_add(doc.content.validate_len()?);
            if let Some(id) = &doc.id {
                if id.is_empty() || !ids.insert(id) {
                    return Err(Error::InvalidInput(
                        "duplicate or empty rerank document id".into(),
                    ));
                }
                bytes = bytes.saturating_add(id.len());
            }
        }
        if bytes > self.input_bytes.get() {
            return Err(Error::LimitExceeded {
                what: "rerank input bytes".into(),
                limit: self.input_bytes.get(),
            });
        }
        Ok(())
    }
}

/// Original document identity and the score the model actually reported.
#[derive(Debug, PartialEq)]
pub struct RankedDocument {
    /// Zero-based index in the submitted request.
    pub index: usize,
    /// Host correlation id at that index, if supplied.
    pub id: Option<String>,
    /// Native relevance score. No normalization or calibration is implied.
    pub score: f64,
}

/// One native ranking in provider-returned order.
pub struct RerankResponse {
    /// Service-assigned id where reported.
    pub request_id: Option<String>,
    /// Ranked documents; never sorted again by Norte.
    pub results: Vec<RankedDocument>,
    /// Billing or token counters only when provided.
    pub usage: Option<Usage>,
}

/// A dedicated native ranking port, never a fallback to similarity or prompting.
#[async_trait::async_trait]
pub trait Reranker: Send + Sync {
    /// Model and provider bound to this port.
    fn reference(&self) -> &ModelRef;
    /// Score the given documents against the query.
    ///
    /// # Errors
    ///
    /// Returns an explicit error for unsupported parameters, invalid inputs,
    /// ambiguous correlation, a non-success response or a transport failure.
    async fn rerank(&self, request: RerankRequest) -> Result<RerankResponse>;
}

mod correlation;
pub use correlation::correlate;
