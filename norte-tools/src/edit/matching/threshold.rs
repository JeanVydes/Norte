//! Matching a block against the file: the similarity a block needs to apply.

use super::super::types::EditLimits;
use super::fuzzy::FUZZY_MARGIN;

/// The similarity a block needs to apply, read from the limits: a value that is
/// not a number leaves only exact matches, and one outside `0.0 ..= 1.0` is read
/// as `1.0`, the strict end. An unusable threshold can therefore make an edit
/// stricter or exact, never looser — a sloppy match is the failure that is
/// silent, and a refusal is the one the model can act on.
pub(crate) fn threshold(limits: &EditLimits) -> Option<f64> {
    limits
        .fuzzy_threshold
        .filter(|threshold| threshold.is_finite())
        .map(|threshold| {
            if (0.0..=1.0).contains(&threshold) {
                threshold
            } else {
                1.0
            }
        })
}

/// Whether a window is as good as the best one in the executor's eyes: exactly
/// as good when the block's lines match up to whitespace, and within
/// [`FUZZY_MARGIN`] when the match is by content, where a hair's difference is
/// not grounds to prefer one place over another.
pub(crate) fn is_near(best: f64, other: f64) -> bool {
    if best >= 1.0 {
        other >= 1.0
    } else {
        best - other <= FUZZY_MARGIN
    }
}
