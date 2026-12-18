use norte_core::{Message, ModelRef};

/// A provider and model pair, panicking only on a caller bug.
///
/// # Panics
///
/// Panics when either identifier is invalid.
#[must_use]
pub fn model(provider: &str, model: &str) -> ModelRef {
    match (provider.parse(), model.parse()) {
        (Ok(provider), Ok(model)) => ModelRef::new(provider, model),
        _ => panic!("invalid provider/model pair {provider:?}/{model:?}"),
    }
}

/// A user message carrying `text`.
#[must_use]
pub fn user(text: impl Into<String>) -> Message {
    Message::user(text)
}

/// A system message carrying `text`.
#[must_use]
pub fn system(text: impl Into<String>) -> Message {
    Message::system(text)
}
