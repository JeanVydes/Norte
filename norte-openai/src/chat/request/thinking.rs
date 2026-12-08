//! How a thinking control changes the body, per variant.
//!
//! A wire may express thinking with a field the neutral `reasoning_effort` is
//! not. Some vendors read both, some only their own: which one is the shape's
//! own answer, so it is decided here, variant by variant, instead of a boolean
//! at every call site.
//!
//! The neutral request is always the input: a control says how this wire spells
//! what the request asked for, including the disabled state, and `automatic`
//! writes nothing at all, because the model is the one deciding then.

use norte_core::ReasoningRequest;
use norte_http::{FieldValue, ThinkingControl};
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
    // `Automatic` means the model decides: writing a control would decide for
    // it, so every variant leaves the body alone.
    if reasoning == ReasoningRequest::Automatic {
        return match control {
            ThinkingControl::Field {
                replaces_effort: false,
                ..
            }
            | ThinkingControl::ReasoningObject
            | ThinkingControl::ReasoningSplit
            | ThinkingControl::Budget => Effect::Adds,
            ThinkingControl::None | ThinkingControl::Field { .. } => Effect::Replaces,
        };
    }
    match control {
        ThinkingControl::None => Effect::Replaces,
        ThinkingControl::Budget => {
            // The object is the budget itself, so no budget means no thinking:
            // a zero budget is the wire's own disabled state, not an omission
            // that would let the model choose.
            let budget = match reasoning {
                ReasoningRequest::Budget(budget) => i64::from(budget),
                ReasoningRequest::Disabled => 0,
                // An effort is not a budget: writing the object without one
                // would drop the effort and send no budget at all, so the
                // combination is refused rather than silently downgraded.
                ReasoningRequest::Effort(_) => {
                    body.insert(
                        "thinking".to_owned(),
                        serde_json::json!({ "type": "enabled" }),
                    );
                    return Effect::Replaces;
                }
                _ => return Effect::Replaces,
            };
            body.insert(
                "thinking".to_owned(),
                serde_json::json!({ "type": "enabled", "budget_tokens": budget }),
            );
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
            replaces_effort,
        } => {
            let value = match reasoning {
                ReasoningRequest::Disabled => disabled.as_ref(),
                _ => Some(enabled),
            };
            match value {
                Some(value) => {
                    body.insert(name.clone(), json_of(value));
                }
                // A wire with no disabled value turns thinking off by leaving
                // the field out.
                None => {
                    body.remove(name);
                }
            }
            if *replaces_effort {
                Effect::Replaces
            } else {
                Effect::Adds
            }
        }
    }
}

/// The JSON a typed field value is.
fn json_of(value: &FieldValue) -> Value {
    match value {
        FieldValue::Text(text) => Value::String(text.clone()),
        FieldValue::Flag(flag) => Value::Bool(*flag),
        FieldValue::Count(count) => Value::from(*count),
    }
}
