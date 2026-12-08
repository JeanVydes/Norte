//! The bounds the decoder keeps while a block is open.
//!
//! They are not a second policy beside [`StreamLimits`](norte_core::StreamLimits)
//! and [`EventStreamLimits`](norte_http::eventstream::EventStreamLimits): the
//! first bounds the parts the accumulator closes, the second bounds one frame,
//! and this bounds what the decoder holds *between* frames. It is built from the
//! first where it can be, so a host that raises its stream limits raises these
//! too, and it stays a policy of the decoder rather than of the wire.

use std::collections::BTreeMap;

use norte_core::{Error, Result, StreamLimits};
use norte_http::eventstream::EventStreamLimits;

use crate::converse::types::events::ToolUseStart;

/// What one open block may hold, and how many may be open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The most bytes one block may hold: its text, its signature, its
    /// redacted bytes or its tool arguments.
    pub block_bytes: usize,
    /// The most bytes every open block may hold together.
    pub total_bytes: usize,
    /// The most blocks one response may open, closed ones included.
    pub blocks: usize,
    /// The largest block index accepted, so a hostile index cannot make the
    /// map's key space itself the cost.
    pub index: u32,
    /// The most bytes of usage payload kept.
    pub metadata_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self::from_stream(&StreamLimits::default(), &EventStreamLimits::default())
    }
}

impl Limits {
    /// The decoder's bounds, consistent with the stream's and the framing's.
    ///
    /// The per-block bound is the stream's per-part bound, the total is its
    /// total, and the metadata bound is one frame of the framing: a usage
    /// object is one event, so it cannot honestly need more than a frame.
    #[must_use]
    pub fn from_stream(stream: &StreamLimits, framing: &EventStreamLimits) -> Self {
        Self {
            block_bytes: stream.max_part_bytes,
            total_bytes: stream.max_total_bytes,
            blocks: stream.max_parts,
            index: u32::try_from(stream.max_parts).unwrap_or(u32::MAX),
            metadata_bytes: framing.max_payload_bytes,
        }
    }
}

/// What the decoder has held so far, checked before it grows.
#[derive(Clone, Debug)]
pub(super) struct Budget {
    limits: Limits,
    held: usize,
    /// What each block holds, so closing it gives its bytes back.
    blocks: BTreeMap<u32, usize>,
}

impl Budget {
    pub(super) fn new(limits: Limits) -> Self {
        Self {
            limits,
            held: 0,
            blocks: BTreeMap::new(),
        }
    }

    /// Admits one more block at `index`.
    pub(super) fn part(&mut self, index: u32) -> Result<()> {
        if index > self.limits.index {
            return Err(limit("content block index", self.limits.index as usize));
        }
        if self.blocks.len() >= self.limits.blocks {
            return Err(limit("open content blocks", self.limits.blocks));
        }
        self.blocks.entry(index).or_insert(0);
        Ok(())
    }

    /// Admits `additional` bytes of block `index`: at most one block's worth,
    /// and never past the total every open block shares.
    ///
    /// The bytes are charged to the block, so closing it gives them back: a
    /// long answer is many blocks seen one after another, not all at once.
    pub(super) fn grow(&mut self, index: u32, additional: usize, what: &str) -> Result<()> {
        if additional > self.limits.block_bytes {
            return Err(limit(what, self.limits.block_bytes));
        }
        let held = self
            .held
            .checked_add(additional)
            .ok_or_else(|| limit("bytes held by the decoder", self.limits.total_bytes))?;
        if held > self.limits.total_bytes {
            return Err(limit(what, self.limits.total_bytes));
        }
        self.held = held;
        if let Some(bytes) = self.blocks.get_mut(&index) {
            *bytes = bytes.saturating_add(additional);
        }
        Ok(())
    }

    /// Admits a tool start: its id and name are bytes it holds.
    pub(super) fn tool(&mut self, index: u32, tool: &ToolUseStart) -> Result<()> {
        let bytes = tool.tool_use_id.len().saturating_add(tool.name.len());
        if bytes > self.limits.block_bytes {
            return Err(limit("tool call identity", self.limits.block_bytes));
        }
        self.grow(index, bytes, "tool call identity")
    }

    /// Admits an opaque value kept whole, measured by its serialized size.
    pub(super) fn opaque(
        &mut self,
        index: u32,
        value: &serde_json::Value,
        what: &str,
    ) -> Result<()> {
        let bytes = value.to_string().len();
        if bytes > self.limits.block_bytes {
            return Err(limit(what, self.limits.block_bytes));
        }
        self.grow(index, bytes, what)
    }

    /// Releases what a closed block held.
    pub(super) fn release(&mut self, index: u32) {
        if let Some(held) = self.blocks.remove(&index) {
            self.held = self.held.saturating_sub(held);
        }
    }
}

fn limit(what: &str, limit: usize) -> Error {
    Error::LimitExceeded {
        what: what.to_owned(),
        limit,
    }
}
