//! Common admission rules for native classifiers and moderators.
use crate::{Error, Result};

/// Source bytes charged for independent text samples, including one unit per
/// sample so even a collection of empty strings consumes the caller's budget.
/// This is a lower bound, not the size of the final wire payload.
///
/// # Errors
/// Rejects a request with no samples. A sample may itself be an empty string.
pub fn text_sample_bytes(samples: &[String]) -> Result<usize> {
    if samples.is_empty() {
        return Err(Error::InvalidInput(
            "expected one or more text inputs".into(),
        ));
    }
    Ok(samples
        .iter()
        .fold(samples.len(), |n, s| n.saturating_add(s.len())))
}
