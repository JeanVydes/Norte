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

use std::collections::BTreeMap;

use norte_core::ReasoningRequest;
use norte_http::{FieldValue, Quirk, Quirks, ThinkingControl};
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub(in crate::chat) enum Thinking {
    Budget { thinking: Budget },
    Object { reasoning: Toggle },
    Split { reasoning_split: bool },
    Named(BTreeMap<String, FieldValue>),
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub(in crate::chat) enum Budget {
    Enabled { budget_tokens: u32 },
}
#[derive(Clone, Debug, Serialize)]
pub(in crate::chat) struct Toggle {
    enabled: bool,
}

pub(super) fn projection(quirks: &Quirks, reasoning: ReasoningRequest) -> (Option<Thinking>, bool) {
    let Some(control) = quirks.iter().find_map(|q| match q {
        Quirk::ThinkingControl(c) => Some(c),
        _ => None,
    }) else {
        return (None, false);
    };
    if reasoning == ReasoningRequest::Automatic {
        return (None, false);
    }
    let on = reasoning != ReasoningRequest::Disabled;
    match control {
        ThinkingControl::None => (None, true),
        ThinkingControl::Budget => {
            let n = match reasoning {
                ReasoningRequest::Budget(n) => n,
                ReasoningRequest::Disabled => 0,
                _ => return (None, true),
            };
            (
                Some(Thinking::Budget {
                    thinking: Budget::Enabled { budget_tokens: n },
                }),
                true,
            )
        }
        ThinkingControl::ReasoningObject => (
            Some(Thinking::Object {
                reasoning: Toggle { enabled: on },
            }),
            false,
        ),
        ThinkingControl::ReasoningSplit => (
            Some(Thinking::Split {
                reasoning_split: on,
            }),
            false,
        ),
        ThinkingControl::Field {
            name,
            enabled,
            disabled,
            replaces_effort,
        } => {
            let value = if on { Some(enabled) } else { disabled.as_ref() };
            (
                value.map(|v| Thinking::Named(BTreeMap::from([(name.clone(), v.clone())]))),
                *replaces_effort,
            )
        }
    }
}
