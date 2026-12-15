//! The stream's budget: bytes held across every part and continuity token.
//!
//! Two bounds are separate on purpose. A part is bounded on its own (the
//! largest one the stream may hold), and the stream is bounded as a whole (what
//! every part together may cost), because a stream of many small parts can
//! exhaust memory without any one of them being large.

use super::{Error, Result, StreamAccumulator};
use crate::stream::budget::check_growth;

impl StreamAccumulator {
    pub(super) fn check(&self, bytes: usize) -> Result<()> {
        if bytes > self.limits.max_part_bytes {
            return Err(Error::LimitExceeded {
                what: "streamed part".to_owned(),
                limit: self.limits.max_part_bytes,
            });
        }
        Ok(())
    }

    /// Charges `additional` bytes to the whole stream, not to one part, and
    /// refuses the event that would pass the total budget.
    pub(super) fn charge(&mut self, additional: usize) -> Result<()> {
        let held = check_growth(
            self.held,
            additional,
            self.limits.max_total_bytes,
            "streamed answer",
        )?;
        self.held = held;
        Ok(())
    }

    /// Replaces one token's charge without changing other retained bytes.
    pub(super) fn replace_continuity_charge(&mut self, prior: usize, bytes: usize) -> Result<()> {
        if bytes > self.limits.max_continuity_bytes {
            return Err(Error::LimitExceeded {
                what: "continuity token".to_owned(),
                limit: self.limits.max_continuity_bytes,
            });
        }
        let remaining = self
            .held
            .checked_sub(prior)
            .ok_or_else(|| Error::Codec("continuity charge exceeds held bytes".to_owned()))?;
        self.held = check_growth(
            remaining,
            bytes,
            self.limits.max_total_bytes,
            "streamed answer",
        )?;
        Ok(())
    }
}
