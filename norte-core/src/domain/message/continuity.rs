//! Recursive continuity accessors on [`Message`].

use super::Message;
use crate::domain::continuity::ContinuityToken;
use crate::domain::part::Part;

impl Message {
    /// Whether any part of this message (including nested `ToolResult` parts)
    /// carries a continuity token.
    #[must_use]
    pub fn has_continuity(&self) -> bool {
        self.parts.iter().any(Part::has_continuity)
    }

    /// Returns this message with all continuity tokens stripped, including
    /// tokens nested inside `ToolResult` parts.
    #[must_use]
    pub fn without_continuity(mut self) -> Self {
        self.parts = self
            .parts
            .into_iter()
            .map(Part::without_continuity)
            .collect();
        self
    }

    /// Visits every continuity token in this message (including nested
    /// `ToolResult` parts) in pre-order under explicit depth and part bounds.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::InvalidInput`] on traversal-bound violations, or
    /// propagates any error returned by `visit`.
    pub fn try_visit_continuity<'a>(
        &'a self,
        max_depth: usize,
        max_parts: usize,
        visited_parts: &mut usize,
        visit: &mut impl FnMut(&'a ContinuityToken) -> Result<(), crate::Error>,
    ) -> Result<(), crate::Error> {
        for part in &self.parts {
            part.try_visit_continuity(max_depth, max_parts, visited_parts, visit)?;
        }
        Ok(())
    }
}
