//! The bounds one stream is folded under.

use serde::{Deserialize, Serialize};

/// The bound applied by [`crate::StreamAccumulator`] to one unfinished part.
///
/// Event-channel capacity is owned by the consumer because the model port does
/// not create a channel. Adapters and transports may enforce additional wire
/// size limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamLimits {
    /// Maximum bytes held for one unfinished part.
    pub max_part_bytes: usize,
    /// Maximum bytes held across every unfinished part: the budget the
    /// accumulator actually enforces, since a stream of many small parts costs
    /// as much as one big part.
    pub max_total_bytes: usize,
    /// Maximum parts one stream may produce, closed ones included.
    pub max_parts: usize,
    /// Maximum bytes one continuity token may carry. It is its own limit
    /// because a token is opaque vendor state whose size has nothing to do with
    /// the visible text beside it.
    pub max_continuity_bytes: usize,
}

impl Default for StreamLimits {
    fn default() -> Self {
        Self {
            max_part_bytes: 8 * 1024 * 1024,
            max_total_bytes: 32 * 1024 * 1024,
            max_parts: 4096,
            max_continuity_bytes: 1024 * 1024,
        }
    }
}
