//! The `output_config` object: the effort name and the structured-output schema.

use norte_core::ModelRequest;
use norte_http::{Quirk, Quirks};
use serde::Serialize;
use serde_json::Value;

use super::effort_name;

/// The generation settings that are not sampling.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct OutputConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<OutputFormat>,
}

/// The structured-output request.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct OutputFormat {
    #[serde(rename = "type")]
    pub kind: OutputFormatKind,
    pub schema: Value,
}

/// The structured-output spelling this wire has.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OutputFormatKind {
    JsonSchema,
}

/// The generation settings that are not sampling, when the request has any.
///
/// The effort is the neutral name, or the one the wire's rename map gives it
/// ([`Quirk::ReasoningEffortMap`]).
pub(super) fn output_config(request: &ModelRequest, quirks: &Quirks) -> Option<OutputConfig> {
    let effort = effort_name(request.reasoning);
    let format = request
        .params
        .output_schema
        .as_ref()
        .map(|schema| OutputFormat {
            kind: OutputFormatKind::JsonSchema,
            schema: schema.clone(),
        });
    let spelled = effort.map(|name| rename(quirks, name));
    (spelled.is_some() || format.is_some()).then_some(OutputConfig {
        effort: spelled,
        format,
    })
}

/// The effort name as the wire spells it: the rename map's value, or the
/// neutral name when the map has no entry for it.
///
/// The answer is owned because it may come from either the map (borrowed from
/// `quirks`) or the neutral name (a constant): a single borrowed lifetime could
/// not cover both.
fn rename(quirks: &Quirks, name: &str) -> String {
    quirks
        .iter()
        .find_map(|quirk| match quirk {
            Quirk::ReasoningEffortMap(map) => Some(map),
            _ => None,
        })
        .and_then(|map| map.get(name))
        .cloned()
        .unwrap_or_else(|| name.to_owned())
}
