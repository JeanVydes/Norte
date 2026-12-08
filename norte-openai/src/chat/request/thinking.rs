//! How a thinking control changes the body, per variant.
//!
//! A wire may express thinking with a field the neutral `reasoning_effort` is
//! not. Some vendors read both, some only their own: which one is the shape's
//! own answer, so it is decided here, variant by variant, instead of a boolean
//! at every call site.
//!
//! The neutral request is always the input: a control says how this wire spells
//! what the request asked for, including the disabled state.

use norte_core::ReasoningRequest;
use norte_http::ThinkingControl;
use serde_json::{Map, Value};

/// What a control does to the body.
pub(super) enum Effect {
    /// The control is the only field this wire reads: the effort is removed.
    Replaces,
    /// The control is written beside the effort, which stays.
    Adds,
}

/// Applies `control` for `reasoning`, and says what it did to the effort.
pub(super) fn apply(
    control: &ThinkingControl,
    reasoning: ReasoningRequest,
    body: &mut Map<String, Value>,
) -> Effect {
    match control {
        ThinkingControl::None => Effect::Replaces,
        ThinkingControl::Budget => {
            if let ReasoningRequest::Budget(budget) = reasoning {
                body.insert(
                    "thinking".to_owned(),
                    serde_json::json!({ "type": "enabled", "budget_tokens": budget }),
                );
            }
            Effect::Replaces
        }
        ThinkingControl::ReasoningObject => {
            body.insert(
                "reasoning".to_owned(),
                serde_json::json!({ "enabled": !matches!(reasoning, ReasoningRequest::Disabled) }),
            );
            Effect::Adds
        }
        ThinkingControl::ReasoningSplit => {
            body.insert(
                "reasoning_split".to_owned(),
                Value::Bool(!matches!(reasoning, ReasoningRequest::Disabled)),
            );
            Effect::Adds
        }
        ThinkingControl::Field {
            name,
            enabled,
            disabled,
        } => {
            let value = match reasoning {
                ReasoningRequest::Disabled => disabled.as_deref(),
                _ => Some(enabled.as_str()),
            };
            match value {
                Some(value) => {
                    body.insert(name.clone(), Value::String(value.to_owned()));
                }
                // A wire with no disabled value turns thinking off by leaving
                // the field out.
                None => {
                    body.remove(name);
                }
            }
            Effect::Adds
        }
    }
}
