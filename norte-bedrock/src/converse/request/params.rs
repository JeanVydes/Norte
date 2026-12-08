//! The sampling parameters, the output configuration, and the reasoning
//! controls that are not sampling.
//!
//! Every neutral parameter is mapped to the one field `Converse` has for it, or
//! refused: a wire that dropped `top_k` because it has no `top_k` field would
//! silently change what the host asked for. Where the field is the model's own
//! (`top_k`, `thinking`) it travels through `additionalModelRequestFields`, the
//! extension surface, never a guess at the model's name.
//!
//! The reasoning controls are the model's, not the wire's: `Converse`
//! normalizes how reasoning is *reported*, but a budget or an effort is a field
//! of one model family. So what this wire writes is decided by the profile's
//! [`ThinkingControl`] quirk, and nothing is selected by inspecting a model id.

use norte_core::{ModelRequest, ReasoningEffort, ReasoningRequest, Result};
use norte_http::{Quirk, Quirks, ThinkingControl};

use super::super::types::request::{
    InferenceConfig, JsonSchema, OutputConfig, TextFormat, TextFormatKind, TextFormatStructure,
};

/// The sampling and output limits of `request`.
pub(super) fn inference_config(request: &ModelRequest, quirks: &Quirks) -> InferenceConfig {
    let params = &request.params;
    InferenceConfig {
        max_tokens: params.max_output_tokens,
        temperature: params.temperature,
        top_p: params.top_p,
        stop_sequences: if quirks.contains(&Quirk::NoStopSequences) {
            Vec::new()
        } else {
            params.stop_sequences.clone()
        },
    }
}

/// The effort name this wire writes, when the request names one and the wire
/// declares the field.
pub(super) fn output_config(
    request: &ModelRequest,
    quirks: &Quirks,
    schema_name: Option<&str>,
) -> Option<OutputConfig> {
    let effort = match request.reasoning {
        ReasoningRequest::Effort(effort) => Some(effort_name(effort, quirks)).flatten(),
        _ => None,
    };
    let text_format = request
        .params
        .output_schema
        .as_ref()
        .map(|schema| TextFormat {
            kind: TextFormatKind::JsonSchema,
            structure: TextFormatStructure {
                json_schema: JsonSchema {
                    name: schema_name.unwrap_or("output").to_owned(),
                    description: None,
                    // The wire takes the schema as a string: the serialized
                    // document, not the object.
                    schema: schema.to_string(),
                },
            },
        });
    (effort.is_some() || text_format.is_some()).then_some(OutputConfig {
        text_format,
        effort,
    })
}

/// The request fields `Converse` has no shape for, refused rather than
/// dropped.
///
/// `disableParallelToolUse` is a field of some wires' tool choice, not of this
/// one: sending the tools without it would silently allow parallel calls a
/// host asked to prevent, so the request is refused instead.
///
/// # Errors
///
/// Returns a capability error naming the unsupported field.
pub(super) fn check_request(model: &norte_core::ModelRef, request: &ModelRequest) -> Result<()> {
    if request.params.disable_parallel_tool_use.is_some() {
        return Err(norte_core::Error::Capability {
            model: model.clone(),
            feature: "disable_parallel_tool_use on the converse wire".to_owned(),
        });
    }
    Ok(())
}

/// The negative controls the wire has no field for, refused rather than dropped.
///
/// A `Budget` is refused because `Converse` has no budget field: a model that
/// takes one takes it through its own `additionalModelRequestFields`, which
/// the host writes as an extension.
///
/// # Errors
///
/// Returns a capability error naming the unsupported control.
pub(super) fn check_reasoning(
    model: &norte_core::ModelRef,
    request: &ModelRequest,
    quirks: &Quirks,
) -> Result<()> {
    let refuses = |quirk: fn(&Quirk) -> bool| quirks.iter().any(quirk);
    match request.reasoning {
        ReasoningRequest::Budget(_) => Err(norte_core::Error::Capability {
            model: model.clone(),
            feature: "a reasoning token budget without a model field for it".to_owned(),
        }),
        ReasoningRequest::Disabled
            if refuses(|quirk| matches!(quirk, Quirk::ThinkingControl(ThinkingControl::None))) =>
        {
            Err(norte_core::Error::Capability {
                model: model.clone(),
                feature: "disabling reasoning on a wire with no field for it".to_owned(),
            })
        }
        _ => Ok(()),
    }
}

/// The effort name the wire writes: the neutral one, or the rename map's.
fn effort_name(effort: ReasoningEffort, quirks: &Quirks) -> Option<String> {
    let neutral = match effort {
        ReasoningEffort::Minimal => "minimal",
        ReasoningEffort::Low => "low",
        ReasoningEffort::Medium => "medium",
        ReasoningEffort::High => "high",
        ReasoningEffort::XHigh => "xhigh",
        ReasoningEffort::Max => "max",
        _ => return None,
    };
    let renamed = quirks.iter().find_map(|quirk| match quirk {
        Quirk::ReasoningEffortMap(map) => Some(map.clone()),
        _ => None,
    });
    Some(match renamed {
        Some(map) => map
            .get(neutral)
            .cloned()
            .unwrap_or_else(|| neutral.to_owned()),
        None => neutral.to_owned(),
    })
}
