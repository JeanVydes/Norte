//! Reasoning items of the `Responses` stream: how much of them the vendor
//! showed, and the text that carries it.
//!
//! A reasoning item arrives either as summary deltas or as full text deltas,
//! and its `summary` array says which one a later replay can expect. The
//! visibility is read from that array, so a caller knows whether it has the
//! whole reasoning or a provider-written summary of it.

use serde_json::Value;

use norte_core::ReasoningVisibility;

/// Whether the item carries a summary the vendor wrote, or the reasoning
/// itself, redacted.
pub(super) fn reasoning_visibility(item: &Value) -> ReasoningVisibility {
    if has_summary(item) {
        ReasoningVisibility::Summary
    } else {
        ReasoningVisibility::Redacted
    }
}

/// The summary text of an item, its parts joined in order.
pub(super) fn summary_text(item: &Value) -> String {
    item.get("summary")
        .and_then(Value::as_array)
        .map(|parts| {
            parts
                .iter()
                .filter_map(|part| norte_core::wire::opt_str(part, "text"))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

/// Whether the summary holds at least one non-empty text part.
fn has_summary(item: &Value) -> bool {
    item.get("summary")
        .and_then(Value::as_array)
        .is_some_and(|parts| {
            parts.iter().any(|part| {
                norte_core::wire::opt_str(part, "text").is_some_and(|text| !text.is_empty())
            })
        })
}
