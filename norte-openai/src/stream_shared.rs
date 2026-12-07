//! What a stream decoder shares across wires: reading a vendor's logprob
//! entries and its error envelope into the neutral types.
//!
//! The events differ per wire; these two readers do not. They are free
//! functions, not a trait: nothing here is stateful, and a trait would only add
//! a name to the same two functions.

use norte_core::{
    Error, LogprobAlternative, LogprobValue, ProviderError, ProviderErrorKind, TokenLogprob,
};
use serde_json::Value;

/// Reads one vendor logprob entry, keeping any field the neutral vocabulary does
/// not model in `extension`. Without a token and a probability the entry is
/// dropped rather than guessed at.
pub fn token_logprob(value: &Value) -> Option<TokenLogprob> {
    let mut fields = value.as_object()?.clone();
    let Some(Value::String(token)) = fields.remove("token") else {
        return None;
    };
    let logprob = fields
        .remove("logprob")
        .and_then(|value| value.as_f64())
        .map(LogprobValue::new)?;
    let bytes = match fields.remove("bytes") {
        Some(Value::Array(bytes)) => Some(
            bytes
                .iter()
                .filter_map(|byte| byte.as_u64().and_then(|byte| u8::try_from(byte).ok()))
                .collect(),
        ),
        _ => None,
    };
    let alternatives = match fields.remove("top_logprobs") {
        Some(Value::Array(top)) => top.iter().filter_map(alternative).collect(),
        _ => Vec::new(),
    };
    Some(TokenLogprob {
        token,
        logprob,
        bytes,
        alternatives,
        extension: fields.into_iter().collect(),
    })
}

/// Reads one runner-up token from a vendor top list.
pub fn alternative(value: &Value) -> Option<LogprobAlternative> {
    let mut fields = value.as_object()?.clone();
    let Some(Value::String(token)) = fields.remove("token") else {
        return None;
    };
    let logprob = fields
        .remove("logprob")
        .and_then(|value| value.as_f64())
        .map(LogprobValue::new)?;
    let bytes = match fields.remove("bytes") {
        Some(Value::Array(bytes)) => Some(
            bytes
                .iter()
                .filter_map(|byte| byte.as_u64().and_then(|byte| u8::try_from(byte).ok()))
                .collect(),
        ),
        _ => None,
    };
    Some(LogprobAlternative {
        token,
        logprob,
        bytes,
        extension: fields.into_iter().collect(),
    })
}

/// The provider error for a vendor's error envelope, with its code kept.
pub fn provider_error(message: &str, code: Option<&str>) -> Error {
    let mut provider = ProviderError::new(ProviderErrorKind::Other, message.to_owned());
    if let Some(code) = code {
        provider = provider.with_code(code.to_owned());
    }
    Error::provider(provider)
}
