//! The parts of a stream: starting one, keeping the indices bounded, and
//! registering the ones that closed.
//!
//! An index is a slot the stream may use once: it can be open, closed, or carry
//! a continuity token, and the union of those is what the part budget bounds.
//! A part that closed never reopens, and an index that was never registered is
//! the only one a new part may take.

use super::{CallId, Citation, Error, Part, Partial, Result, StreamAccumulator, check_growth};
use crate::ContinuityToken;

/// A token charged by the fold, distinct from one embedded in a whole part.
#[derive(Clone, Debug)]
pub(super) enum RetainedContinuity {
    /// Held separately for an open or unsupported part.
    Detached(ContinuityToken),
    /// The charged bytes are in the completed part's own field.
    Attached,
}

impl StreamAccumulator {
    pub(super) fn begin(&mut self, index: u32, partial: Partial) -> Result<Option<Part>> {
        if self.partials.contains_key(&index) {
            return Err(Error::Codec(format!(
                "part already started at index {index}"
            )));
        }
        self.ensure_part_capacity(index)?;
        self.charge(partial.held())?;
        self.partials.insert(index, partial);
        Ok(None)
    }

    /// Refuses a new index once the stream knows as many as its budget allows.
    ///
    /// The invariant is over unique indices, `|partials ∪ complete ∪
    /// continuity| <= max_parts`, not over transitions: a delta on a part that
    /// already exists changes nothing, and closing one does not free its slot.
    /// Every path that registers an index calls this first, because a part can
    /// also start implicitly (a delta on an unseen index) or arrive whole.
    pub(super) fn ensure_part_capacity(&self, index: u32) -> Result<()> {
        if self.partials.contains_key(&index)
            || self.complete.contains_key(&index)
            || self.continuity.contains_key(&index)
        {
            return Ok(());
        }
        // The union, not the sum of the lengths: one index can be in two maps
        // (a closed part with a continuity token), and counting it twice would
        // refuse a stream that fits.
        let known = self
            .partials
            .keys()
            .chain(self.complete.keys())
            .chain(self.continuity.keys())
            .collect::<std::collections::BTreeSet<_>>()
            .len();
        if known >= self.limits.max_parts {
            return Err(Error::LimitExceeded {
                what: "streamed parts".to_owned(),
                limit: self.limits.max_parts,
            });
        }
        Ok(())
    }

    pub(super) fn begin_tool_call(
        &mut self,
        index: u32,
        call_id: CallId,
        name: String,
    ) -> Result<Option<Part>> {
        check_growth(0, name.len(), self.limits.max_part_bytes, "streamed part")?;
        self.begin(
            index,
            Partial::ToolCall {
                call_id,
                name,
                arguments: String::new(),
            },
        )
    }

    pub(super) fn add_citation(&mut self, index: u32, citation: Citation) -> Result<Option<Part>> {
        self.ensure_part_capacity(index)?;
        // The transition is validated first: a refused citation must not have
        // charged the budget it was never allowed to spend.
        if let Some(other) = self.partials.get(&index) {
            if !matches!(other, Partial::Text { .. }) {
                return Err(Error::Codec(format!(
                    "citation for a non-text part: {other:?}"
                )));
            }
        }
        self.charge(citation.held())?;
        match self.partials.entry(index).or_insert_with(|| Partial::Text {
            text: String::new(),
            citations: Vec::new(),
        }) {
            Partial::Text { citations, .. } => {
                citations.push(citation);
                Ok(None)
            }
            other => Err(Error::Codec(format!(
                "citation for a non-text part: {other:?}"
            ))),
        }
    }

    /// Registers a closed part, after checking that its index may be new.
    ///
    /// # Errors
    ///
    /// Returns [`Error::LimitExceeded`] when the stream already holds as many
    /// parts as its budget allows.
    pub(super) fn complete(&mut self, index: u32, mut part: Part) -> Result<Part> {
        self.ensure_part_capacity(index)?;
        if let Some(token) = self.take_detached_continuity(index) {
            if let Some(slot) = Self::continuity_slot(&mut part) {
                *slot = Some(token);
                self.continuity.insert(index, RetainedContinuity::Attached);
            }
        }
        self.partials.remove(&index);
        self.complete.insert(index, part.clone());
        Ok(part)
    }

    /// Attaches the continuity token for the part at `index`, including a part
    /// that has already completed.
    ///
    /// # Errors
    ///
    /// Returns [`Error::LimitExceeded`] when the token is larger than the
    /// continuity budget, or when the stream as a whole is.
    pub fn attach_continuity(&mut self, index: u32, token: ContinuityToken) -> Result<()> {
        self.ensure_part_capacity(index)?;
        let charged = self
            .retained_continuity(index)
            .map_or(0, ContinuityToken::len);
        self.replace_continuity_charge(charged, token.len())?;
        let retained = if let Some(slot) = self
            .complete
            .get_mut(&index)
            .and_then(Self::continuity_slot)
        {
            *slot = Some(token);
            RetainedContinuity::Attached
        } else {
            RetainedContinuity::Detached(token)
        };
        self.continuity.insert(index, retained);
        Ok(())
    }

    /// Merge a wire fragment into its part's current replay token, before or
    /// after the part closes, under the accumulator's continuity byte budget.
    ///
    /// # Errors
    /// Propagates wire merge errors and the limits of [`Self::attach_continuity`].
    pub fn merge_continuity(
        &mut self,
        index: u32,
        fragment: crate::ContinuityFragment,
        adapter: &dyn crate::ContinuityAdapter,
    ) -> Result<()> {
        self.ensure_part_capacity(index)?;
        let prior = self
            .retained_continuity(index)
            .or_else(|| self.complete.get(&index).and_then(Part::continuity));
        let token = adapter.merge(prior.cloned(), fragment)?;
        self.attach_continuity(index, token)
    }

    fn retained_continuity(&self, index: u32) -> Option<&ContinuityToken> {
        match self.continuity.get(&index)? {
            RetainedContinuity::Detached(token) => Some(token),
            RetainedContinuity::Attached => self.complete.get(&index).and_then(Part::continuity),
        }
    }

    /// Takes a separately held token while assembling its partial or whole part.
    pub(super) fn take_detached_continuity(&mut self, index: u32) -> Option<ContinuityToken> {
        match self.continuity.remove(&index)? {
            RetainedContinuity::Detached(token) => Some(token),
            RetainedContinuity::Attached => None,
        }
    }

    /// The field of a closed part that holds its continuity token, when it has
    /// one.
    fn continuity_slot(part: &mut Part) -> Option<&mut Option<ContinuityToken>> {
        match part {
            Part::Text(part) => Some(&mut part.continuity),
            Part::Reasoning(part) => Some(&mut part.continuity),
            Part::ToolCall(part) => Some(&mut part.continuity),
            Part::ProviderToolCall(part) => Some(&mut part.continuity),
            Part::ProviderToolResult(part) => Some(&mut part.continuity),
            Part::Media(_) | Part::ToolResult(_) | Part::Refusal(_) | Part::Extension(_) => None,
        }
    }
}
