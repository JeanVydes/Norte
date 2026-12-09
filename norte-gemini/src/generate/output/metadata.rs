//! Native candidate diagnostics and sources.
use super::super::content::Content;
use super::parts::Part;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
/// Native source list used to ground generated text.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Grounding {
    /// Grounding sources.
    #[serde(default)]
    pub grounding_chunks: Vec<Chunk>,
    /// Associations between generated segments and sources.
    #[serde(default)]
    pub grounding_supports: Vec<Support>,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
/// Association between a generated segment and its sources.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Support {
    /// Corresponding output segment.
    pub segment: Option<Segment>,
    /// Indices into the grounding chunk list.
    #[serde(default)]
    pub grounding_chunk_indices: Vec<u32>,
    /// Vendor confidence scores.
    #[serde(default)]
    pub confidence_scores: Vec<f64>,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
/// Text range in a generated part.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Segment {
    /// Start offset.
    pub start_index: Option<u32>,
    /// End offset.
    pub end_index: Option<u32>,
    /// Content part index.
    pub part_index: Option<u32>,
    /// Text in the range.
    pub text: Option<String>,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
/// Retrieved source used for grounding.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chunk {
    /// Web source.
    pub web: Option<Source>,
    /// Indexed retrieval source.
    pub retrieved_context: Option<Source>,
    /// Maps source.
    pub maps: Option<Source>,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
/// A native source with an optional URI and title.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    /// Resource URI.
    pub uri: Option<String>,
    /// Native source title.
    pub title: Option<String>,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
/// A source attribution attached to a candidate.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attribution {
    /// Native source identity.
    pub source_id: Option<AttributionId>,
    /// Content to which the source refers.
    pub content: Option<Content<Option<String>, Part>>,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
/// Reference to an attributed native grounding chunk.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttributionId {
    /// Grounding chunk, when provided.
    pub grounding_chunk: Option<Chunk>,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
/// Native source citations reported for a candidate.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Citations {
    /// Citation sources.
    #[serde(default)]
    pub citation_sources: Vec<CitationSource>,
    /// Alternative native citations list.
    #[serde(default)]
    pub citations: Vec<CitationSource>,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
/// Native citation, retaining ranges and licensing.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CitationSource {
    /// Resource URI.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
    /// Resource title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Start offset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_index: Option<u32>,
    /// End offset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_index: Option<u32>,
    /// License label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    /// Publication date, possibly partial.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publication_date: Option<PublicationDate>,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
/// A provider date with potentially unspecified components.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicationDate {
    /// Year.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
    /// Month.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub month: Option<i32>,
    /// Day.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub day: Option<i32>,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
/// Token choices at each generation step.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Probabilities {
    /// Chosen tokens.
    #[serde(default)]
    pub chosen_candidates: Vec<Token>,
    /// Ranked alternatives per position.
    #[serde(default)]
    pub top_candidates: Vec<Alternatives>,
    /// Provider-reported aggregate log probability.
    pub log_probability_sum: Option<f64>,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
/// Ranked native tokens at a generation step.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Alternatives {
    /// Token alternatives.
    #[serde(default)]
    pub candidates: Vec<Token>,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
/// One chosen token or alternative.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Token {
    /// Provider token text.
    pub token: Option<String>,
    /// Token log probability.
    pub log_probability: Option<f64>,
    /// Vendor tokenizer identifier.
    pub token_id: Option<i64>,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
