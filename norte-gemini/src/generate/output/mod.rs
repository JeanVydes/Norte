//! Typed native `GenerateContent` output shared by streaming and batch transports.
pub mod metadata;
pub mod parts;
pub mod usage;
use super::content::Content;
use metadata::{Attribution, Citations, Grounding, Probabilities};
use parts::Part;
use serde::Deserialize;
use serde_json::{Map, Value};
use usage::UsageMetadata;
/// A `GenerateContent` response, used by both SSE frames and Batch records.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Generated {
    /// Ranked candidates; may be empty for safety blocks or metadata-only frames.
    #[serde(default)]
    pub candidates: Vec<Candidate>,
    /// Token counts for this response.
    pub usage_metadata: Option<UsageMetadata>,
    /// Resolved model revision.
    pub model_version: Option<String>,
    /// Provider response identifier.
    pub response_id: Option<String>,
    /// Prompt-level blocking feedback.
    pub prompt_feedback: Option<Feedback>,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
/// One native generation candidate.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    /// Native candidate index.
    pub index: Option<u32>,
    /// Generated parts in native order.
    pub content: Option<Content<Option<String>, Part>>,
    /// Native (open-ended) stop reason.
    pub finish_reason: Option<String>,
    /// Native safety evaluations.
    #[serde(default)]
    pub safety_ratings: Vec<Rating>,
    /// Grounding metadata.
    pub grounding_metadata: Option<Grounding>,
    /// Source attributions.
    #[serde(default)]
    pub grounding_attributions: Vec<Attribution>,
    /// Native source citations.
    pub citation_metadata: Option<Citations>,
    /// Token-level log probabilities.
    pub logprobs_result: Option<Probabilities>,
    /// Average log probability for this candidate.
    pub avg_logprobs: Option<f64>,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
/// Native prompt-level safety feedback.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Feedback {
    /// Native block reason.
    pub block_reason: Option<String>,
    /// Safety evaluations.
    #[serde(default)]
    pub safety_ratings: Vec<Rating>,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
/// Gemini safety labels and scores.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rating {
    /// Native policy category.
    pub category: String,
    /// Probability bucket.
    pub probability: Option<String>,
    /// Severity bucket.
    pub severity: Option<String>,
    /// Block decision when supplied.
    pub blocked: Option<bool>,
    /// Native numeric probability.
    pub probability_score: Option<f64>,
    /// Native numeric severity.
    pub severity_score: Option<f64>,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
