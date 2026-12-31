//! Growing a partial: one delta at a time, charging each before keeping it.
//!
//! A delta that targets an index with no open part starts one implicitly,
//! because the wire may begin a part with its first text instead of an explicit
//! start event. Every growth is charged against both the part's own bound and
//! the stream's total before the bytes are kept.

use super::assemble::parse_arguments;
use super::{
    CallId, Error, MediaChunkEnd, MediaKind, MediaMetadata, MediaPart, MediaSource, MimeType, Part,
    Partial, ReasoningVisibility, Result, StreamAccumulator, ToolCallPart, ToolName, check_growth,
};

impl StreamAccumulator {
    pub(super) fn grow_text(&mut self, index: u32, text: &str) -> Result<Option<Part>> {
        let limit = self.limits.max_part_bytes;
        self.ensure_part_capacity(index)?;
        let held_len = match self.partials.get(&index) {
            Some(Partial::Text { text, .. }) => text.len(),
            Some(other) => {
                return Err(Error::Codec(format!(
                    "text delta for a non-text part: {other:?}"
                )));
            }
            None => 0,
        };
        let grown = check_growth(held_len, text.len(), limit, "streamed part")?;
        self.charge(grown.saturating_sub(held_len))?;
        match self.partials.entry(index).or_insert_with(|| Partial::Text {
            text: String::new(),
            citations: Vec::new(),
        }) {
            Partial::Text { text: held, .. } => held.push_str(text),
            other => {
                return Err(Error::Codec(format!(
                    "text delta for a non-text part: {other:?}"
                )));
            }
        }
        self.check(grown)?;
        Ok(None)
    }

    pub(super) fn grow_reasoning(&mut self, index: u32, text: &str) -> Result<Option<Part>> {
        let limit = self.limits.max_part_bytes;
        self.ensure_part_capacity(index)?;
        let held_len = match self.partials.get(&index) {
            Some(Partial::Reasoning { text, .. }) => text.len(),
            Some(other) => {
                return Err(Error::Codec(format!(
                    "reasoning delta for a non-reasoning part: {other:?}"
                )));
            }
            None => 0,
        };
        let grown = check_growth(held_len, text.len(), limit, "streamed part")?;
        // The budget is checked and charged before the part grows: a refused
        // event leaves the accumulator as it was.
        self.charge(grown.saturating_sub(held_len))?;
        match self
            .partials
            .entry(index)
            .or_insert_with(|| Partial::Reasoning {
                visibility: ReasoningVisibility::Full,
                text: String::new(),
            }) {
            Partial::Reasoning { text: held, .. } => held.push_str(text),
            other => {
                return Err(Error::Codec(format!(
                    "reasoning delta for a non-reasoning part: {other:?}"
                )));
            }
        }
        self.check(grown)?;
        Ok(None)
    }

    pub(super) fn grow_refusal(&mut self, index: u32, text: &str) -> Result<Option<Part>> {
        let limit = self.limits.max_part_bytes;
        self.ensure_part_capacity(index)?;
        let held_len = match self.partials.get(&index) {
            Some(Partial::Refusal { text }) => text.len(),
            Some(other) => {
                return Err(Error::Codec(format!(
                    "refusal delta for a non-refusal part: {other:?}"
                )));
            }
            None => 0,
        };
        let grown = check_growth(held_len, text.len(), limit, "streamed part")?;
        self.charge(grown.saturating_sub(held_len))?;
        match self
            .partials
            .entry(index)
            .or_insert_with(|| Partial::Refusal {
                text: String::new(),
            }) {
            Partial::Refusal { text: held } => held.push_str(text),
            other => {
                return Err(Error::Codec(format!(
                    "refusal delta for a non-refusal part: {other:?}"
                )));
            }
        }
        self.check(grown)?;
        Ok(None)
    }

    pub(super) fn grow_tool_call(
        &mut self,
        index: u32,
        call_id: CallId,
        name: Option<String>,
        arguments: &str,
    ) -> Result<Option<Part>> {
        let limit = self.limits.max_part_bytes;
        self.ensure_part_capacity(index)?;
        // Everything the budget needs is measured before the part is borrowed:
        // the check needs `&mut self`, and the entry holds a borrow of it.
        let (held_name, held_arguments) = match self.partials.get(&index) {
            Some(Partial::ToolCall {
                call_id: held_id,
                name,
                arguments,
            }) => {
                if *held_id != call_id {
                    return Err(Error::Codec(format!(
                        "tool call id changed mid-stream at index {index}"
                    )));
                }
                (name.len(), arguments.len())
            }
            Some(other) => {
                return Err(Error::Codec(format!(
                    "tool call delta for a non-tool part: {other:?}"
                )));
            }
            None => (0, 0),
        };
        let current = check_growth(held_name, held_arguments, limit, "streamed part")?;
        let with_name = check_growth(
            current,
            name.as_ref().map_or(0, String::len),
            limit,
            "streamed part",
        )?;
        let next = check_growth(with_name, arguments.len(), limit, "streamed part")?;
        self.charge(next.saturating_sub(held_name.saturating_add(held_arguments)))?;
        match self
            .partials
            .entry(index)
            .or_insert_with(|| Partial::ToolCall {
                call_id,
                name: String::new(),
                arguments: String::new(),
            }) {
            Partial::ToolCall {
                name: held_name,
                arguments: held_arguments,
                ..
            } => {
                if let Some(name) = name {
                    held_name.push_str(&name);
                }
                held_arguments.push_str(arguments);
            }
            other => {
                return Err(Error::Codec(format!(
                    "tool call delta for a non-tool part: {other:?}"
                )));
            }
        }
        self.check(next)?;
        Ok(None)
    }

    /// Closes the tool call at `index`, parsing its accumulated arguments, and
    /// returns the completed part (FR-STREAM-4).
    ///
    /// Validation runs before removing the open partial so a failing close
    /// leaves the accumulator unchanged.
    ///
    /// # Errors
    ///
    /// Returns a codec error when the index holds a non-tool part, the tool
    /// name is invalid, or the accumulated arguments are not valid JSON.
    pub(super) fn close_tool_call(&mut self, index: u32) -> Result<Option<Part>> {
        let Some(partial) = self.partials.get(&index) else {
            return Ok(None);
        };
        let Partial::ToolCall {
            call_id,
            name,
            arguments,
        } = partial
        else {
            return Err(Error::Codec(format!(
                "tool call done for a non-tool part at index {index}"
            )));
        };
        let part = Part::ToolCall(ToolCallPart {
            call_id: *call_id,
            name: ToolName::new(name.clone()).map_err(|error| Error::Codec(error.to_string()))?,
            arguments: parse_arguments(arguments)?,
            continuity: None,
        });
        self.complete(index, part).map(Some)
    }

    /// Replaces the metadata of the media partial at `index` (FR-STREAM-1).
    ///
    /// # Errors
    ///
    /// Returns a codec error when no media partial is open at `index`.
    pub(super) fn set_media_metadata(
        &mut self,
        index: u32,
        metadata: MediaMetadata,
    ) -> Result<Option<Part>> {
        match self.partials.get_mut(&index) {
            Some(Partial::Media { metadata: held, .. }) => {
                *held = metadata;
                Ok(None)
            }
            Some(other) => Err(Error::Codec(format!(
                "media metadata for a non-media part: {other:?}"
            ))),
            None => Err(Error::Codec(format!(
                "media metadata for a closed part at index {index}"
            ))),
        }
    }

    pub(super) fn grow_media(
        &mut self,
        index: u32,
        bytes: &[u8],
        last: MediaChunkEnd,
    ) -> Result<Option<Part>> {
        let limit = self.limits.max_part_bytes;
        self.ensure_part_capacity(index)?;
        // The chunk is measured and charged before the partial is borrowed:
        // the budget check needs `&mut self`, and the entry holds a borrow of
        // it for as long as the match runs.
        let held = match self.partials.get(&index) {
            Some(Partial::Media { bytes, .. }) => bytes.len(),
            Some(other) => {
                return Err(Error::Codec(format!(
                    "media chunk for a non-media part: {other:?}"
                )));
            }
            None => 0,
        };
        check_growth(held, bytes.len(), limit, "streamed media")?;
        self.charge(bytes.len())?;
        let Partial::Media {
            kind,
            mime,
            metadata,
            bytes: held,
        } = self.partials.entry(index).or_insert(Partial::Media {
            kind: MediaKind::Document,
            mime: MimeType::new("application/octet-stream")?,
            metadata: MediaMetadata::default(),
            bytes: Vec::new(),
        })
        else {
            return Err(Error::Codec("media chunk for a non-media part".to_owned()));
        };
        held.extend_from_slice(bytes);
        if last.is_last() {
            let part = Part::Media(MediaPart {
                kind: *kind,
                source: MediaSource::Inline(std::mem::take(held)),
                mime: mime.clone(),
                metadata: metadata.clone(),
            });
            return self.complete(index, part).map(Some);
        }
        Ok(None)
    }
}
