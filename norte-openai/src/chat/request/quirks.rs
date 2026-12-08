//! The quirks of the `Chat Completions` wire, each applied where it belongs.
//!
//! A quirk is a deviation from the reference wire, not a feature of a model, so
//! each one is read here, in the field it changes: the output limit's name, the
//! effort's spelling, the thinking control beside it, and what the finished body
//! may no longer carry.

use norte_core::{Error, ModelRef, ReasoningEffort, ReasoningRequest, Result};
use norte_http::{MaxTokensField, Quirk, Quirks, ThinkingControl};
use serde_json::{Map, Value};

use super::super::types::{Effort, OutputLimit};

/// The output limit, under the field this wire spells it with.
///
/// `max_tokens` is the original name and the default; a vendor that renamed it
/// says so with [`Quirk::MaxTokensField`].
pub(super) fn output_limit(quirks: &Quirks, limit: Option<u64>) -> Option<OutputLimit> {
    let limit = limit?;
    let field = quirks.iter().find_map(|quirk| match quirk {
        Quirk::MaxTokensField(field) => Some(*field),
        _ => None,
    });
    Some(match field {
        Some(MaxTokensField::MaxCompletionTokens) => OutputLimit::MaxCompletionTokens {
            max_completion_tokens: limit,
        },
        _ => OutputLimit::MaxTokens { max_tokens: limit },
    })
}

/// The reasoning effort as this wire spells it.
///
/// The neutral name is the key of a rename map, when the host declared one.
pub(super) fn effort(quirks: &Quirks, request: ReasoningRequest) -> Option<Effort> {
    let renamed = quirks.iter().find_map(|quirk| match quirk {
        Quirk::ReasoningEffortMap(map) => Some(map),
        _ => None,
    });
    match request {
        // The catalogues that accept off spell it as an effort called `none`.
        ReasoningRequest::Disabled => Some(Effort::None),
        ReasoningRequest::Effort(level) => {
            match renamed.and_then(|map| map.get(neutral_name(level))) {
                Some(name) => Some(Effort::Named(name.clone())),
                None => Some(Effort::Level(level)),
            }
        }
        _ => None,
    }
}

/// The neutral name of an effort, as the wire map keys it.
fn neutral_name(effort: ReasoningEffort) -> &'static str {
    match effort {
        ReasoningEffort::Minimal => "minimal",
        ReasoningEffort::Low => "low",
        ReasoningEffort::Medium => "medium",
        ReasoningEffort::High => "high",
        ReasoningEffort::XHigh => "xhigh",
        ReasoningEffort::Max => "max",
        // A level a future core adds: the map is keyed by the neutral name, and
        // an unknown one has none, so nothing is renamed.
        _ => "unknown",
    }
}

/// Adds the thinking control the wire asks for, beside what the body already
/// carries.
///
/// The control is an addition, not a replacement: a wire whose vendor also reads
/// the neutral `reasoning_effort` keeps it, and the vendor's own object is
/// written next to it. Only [`ThinkingControl::None`] says the wire has no field
/// at all, and then the effort is removed because nothing would read it.
///
/// A budget is the one control that is the whole request: the neutral enum has no
/// effort to write when the host asked for a token budget, so the object is the
/// only thing sent.
pub(super) fn thinking(
    quirks: &Quirks,
    reasoning: ReasoningRequest,
    body: &mut Map<String, Value>,
) {
    let control = quirks.iter().find_map(|quirk| match quirk {
        Quirk::ThinkingControl(control) => Some(control.clone()),
        _ => None,
    });
    let Some(control) = control else {
        return;
    };
    match &control {
        ThinkingControl::None => {
            body.remove("reasoning_effort");
        }
        ThinkingControl::Budget => {
            if let ReasoningRequest::Budget(budget) = reasoning {
                body.insert(
                    "thinking".to_owned(),
                    serde_json::json!({ "type": "enabled", "budget_tokens": budget }),
                );
                body.remove("reasoning_effort");
            }
        }
        ThinkingControl::ReasoningObject => {
            body.insert(
                "reasoning".to_owned(),
                serde_json::json!({ "enabled": !matches!(reasoning, ReasoningRequest::Disabled) }),
            );
        }
        ThinkingControl::ReasoningSplit => {
            body.insert("reasoning_split".to_owned(), Value::Bool(true));
        }
        ThinkingControl::Field { name, enabled } => {
            body.insert(name.clone(), Value::String(enabled.clone()));
        }
    }
}

/// Refuses a body that carries a field the profile's quirks forbid.
///
/// It reads the finished body, after the vendor extensions are spliced, so an
/// extension cannot put back what the quirk took out.
///
/// # Errors
///
/// Returns a capability error naming the field and the quirk that forbids it.
pub(super) fn validate(model: &ModelRef, quirks: &Quirks, body: &Map<String, Value>) -> Result<()> {
    for (quirk, field) in [
        (Quirk::NoStreamUsage, "stream_options"),
        (Quirk::NoPromptCacheKey, "prompt_cache_key"),
    ] {
        if quirks.contains(&quirk) && body.contains_key(field) {
            return Err(Error::Capability {
                model: model.clone(),
                feature: format!("`{field}` (the vendor declares {quirk:?})"),
            });
        }
    }
    Ok(())
}
