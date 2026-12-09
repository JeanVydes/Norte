//! Native block shapes and discriminators shared by Messages requests and outputs.
use super::request::CacheControl;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct ToolUseBlock<K = ToolUseKind> {
    #[serde(rename = "type")]
    pub kind: K,
    pub id: String,
    pub name: String,
    #[serde(deserialize_with = "object")]
    pub input: Value,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub cache_control: Option<CacheControl>,
}
fn object<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Value, D::Error> {
    Map::deserialize(d).map(Value::Object)
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ToolUseKind {
    ToolUse,
}

/// The only text block the API has.
#[derive(Clone, Copy, Debug, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum TextKind {
    Text,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum ThinkingBlock {
    Thinking { thinking: String, signature: String },
    RedactedThinking { data: String },
}

#[derive(Serialize)]
pub(super) struct CallBinding<'a> {
    pub tool_use_id: &'a str,
}
