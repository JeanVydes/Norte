//! The `Converse` request body, as typed structures.
//!
//! Every field `Converse` defines, spelled as AWS spells it. The conversation
//! is in [`super::messages`], the tools in [`super::tools`]; what is here is
//! the envelope, the inference parameters, the system field and the output
//! configuration.

use serde::Serialize;
use serde_json::Value;

use super::messages::Message;

/// The body of a `Converse` or `ConverseStream` call.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConverseRequest {
    pub messages: Vec<Message>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<Vec<SystemContent>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inference_config: Option<InferenceConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_config: Option<super::tools::ToolConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_config: Option<OutputConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub additional_model_request_fields: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub additional_model_response_field_paths: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guardrail_config: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub performance_config: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_metadata: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_tier: Option<Value>,
}

/// One element of the `system` field: a text block, or a breakpoint.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct SystemContent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(rename = "cachePoint", skip_serializing_if = "Option::is_none")]
    pub cache_point: Option<CachePoint>,
}

/// A prompt-cache breakpoint.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct CachePoint {
    #[serde(rename = "type")]
    pub kind: CachePointKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttl: Option<String>,
}

/// The only breakpoint kind the wire has.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum CachePointKind {
    Default,
}

impl CachePoint {
    pub(crate) fn new(ttl: Option<String>) -> Self {
        Self {
            kind: CachePointKind::Default,
            ttl,
        }
    }
}

/// The sampling and output limits of the request.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InferenceConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stop_sequences: Vec<String>,
}

/// The output settings that are not sampling.
#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct OutputConfig {
    #[serde(rename = "textFormat", skip_serializing_if = "Option::is_none")]
    pub text_format: Option<TextFormat>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

/// The structured-output request.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TextFormat {
    #[serde(rename = "type")]
    pub kind: TextFormatKind,
    pub structure: TextFormatStructure,
}

/// The only text format the wire has.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TextFormatKind {
    JsonSchema,
}

/// What the schema is wrapped in.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct TextFormatStructure {
    pub json_schema: JsonSchema,
}

/// One `JSON` Schema, named.
///
/// The schema itself is a *string* on this wire: the serialized document, not
/// the object.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct JsonSchema {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub schema: String,
}
