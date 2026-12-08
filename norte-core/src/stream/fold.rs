//! Folding stream events into message parts, bounded by the stream limits.

use super::budget::check_growth;
use super::{
    BTreeMap, CallId, Citation, Error, FinishReason, MediaKind, MediaMetadata, MediaPart,
    MediaSource, MimeType, Part, ProviderToolCallPart, ProviderToolResultPart, ReasoningPart,
    ReasoningVisibility, RefusalPart, Result, StreamEvent, StreamLimits, TextPart, ToolCallPart,
    ToolName, Usage,
};

#[derive(Clone, Debug)]
enum Partial {
    Text {
        text: String,
        citations: Vec<Citation>,
    },
    Reasoning {
        visibility: ReasoningVisibility,
        text: String,
    },
    Refusal {
        text: String,
    },
    ToolCall {
        call_id: CallId,
        name: String,
        arguments: String,
    },
    Media {
        kind: MediaKind,
        mime: MimeType,
        metadata: MediaMetadata,
        bytes: Vec<u8>,
    },
}

impl Partial {
    /// How many bytes this partial holds, for the stream's total budget.
    ///
    /// A citation costs what it carries, not just its title: a URL citation
    /// has no title and is not free, and a source can be a vendor extension
    /// whose whole payload is kept.
    fn held(&self) -> usize {
        match self {
            Self::Text { text, citations } => text
                .len()
                .saturating_add(citations.iter().map(Citation::held).sum()),
            Self::Reasoning { text, .. } | Self::Refusal { text } => text.len(),
            Self::ToolCall {
                name, arguments, ..
            } => name.len().saturating_add(arguments.len()),
            Self::Media { bytes, .. } => bytes.len(),
        }
    }
}

/// Whether a media chunk ends its part.
///
/// The wire carries a flag; the fold acts on an answer, so the flag becomes one
/// before it gets there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MediaChunkEnd {
    /// More bytes follow.
    More,
    /// This chunk completes the part.
    Last,
}

impl MediaChunkEnd {
    /// Whether this chunk completes the part.
    fn is_last(self) -> bool {
        self == Self::Last
    }
}

/// The result of folding a whole stream: the parts, the finish reason and the
/// usage the provider reported.
#[derive(Clone, Debug, Default)]
pub struct Accumulated {
    /// The parts, in index order.
    pub parts: Vec<Part>,
    /// Why the provider stopped generating.
    pub finish_reason: Option<FinishReason>,
    /// The usage the provider reported.
    pub usage: Usage,
}

/// Reassembles a stream into message parts under a fixed memory budget.
///
/// Partial content never reaches the store: the engine forwards completed
/// parts as they close and keeps only the in-flight buffer here.
#[derive(Clone, Debug)]
pub struct StreamAccumulator {
    limits: StreamLimits,
    partials: BTreeMap<u32, Partial>,
    complete: BTreeMap<u32, Part>,
    continuity: BTreeMap<u32, crate::domain::continuity::ContinuityToken>,
    finish_reason: Option<FinishReason>,
    usage: Usage,
    /// Whether [`StreamEvent::Finish`] has been seen: after it only usage and
    /// metadata are accepted.
    finished: bool,
    /// Bytes held across every part and continuity token so far, which is what
    /// the total budget bounds.
    held: usize,
}

impl StreamAccumulator {
    /// An accumulator bounded by the given stream limits.
    #[must_use]
    pub fn new(limits: StreamLimits) -> Self {
        Self {
            limits,
            partials: BTreeMap::new(),
            complete: BTreeMap::new(),
            continuity: BTreeMap::new(),
            finish_reason: None,
            usage: Usage::default(),
            finished: false,
            held: 0,
        }
    }

    /// Applies one event, returning the part it completed, if any.
    ///
    /// # Errors
    ///
    /// Returns a codec error for an event that does not suit the part it targets,
    /// restarts an open part or overwrites a closed part, and
    /// [`Error::LimitExceeded`] once a partial part exceeds its byte budget.
    /// The event is refused when it carries content after a [`StreamEvent::Finish`]:
    /// usage and metadata may still arrive, but a text delta or a new tool call
    /// after the end is a broken stream, not content.
    pub fn apply(&mut self, event: StreamEvent) -> Result<Option<Part>> {
        self.check_index(&event)?;
        self.check_not_finished(&event)?;
        self.dispatch(event)
    }

    /// Refuses an event that carries content after the end of the stream.
    ///
    /// Usage and metadata may still arrive after [`StreamEvent::Finish`], but a
    /// text delta or a new tool call after it is a broken stream, not content.
    fn check_not_finished(&self, event: &StreamEvent) -> Result<()> {
        if self.finished && carries_content(event) {
            return Err(Error::Codec(
                "content after the stream's Finish event".to_owned(),
            ));
        }
        Ok(())
    }

    /// Routes one event to the part it targets, keeping the disjoint operations
    /// (text, reasoning, tools, media) in one visible table.
    #[allow(clippy::too_many_lines)]
    fn dispatch(&mut self, event: StreamEvent) -> Result<Option<Part>> {
        match event {
            StreamEvent::TextStart { index } => self.begin(
                index,
                Partial::Text {
                    text: String::new(),
                    citations: Vec::new(),
                },
            ),
            StreamEvent::TextDelta { index, text } => self.grow_text(index, &text),
            StreamEvent::ReasoningStart { index, visibility } => self.begin(
                index,
                Partial::Reasoning {
                    visibility,
                    text: String::new(),
                },
            ),
            StreamEvent::ReasoningDelta { index, text } => self.grow_reasoning(index, &text),
            StreamEvent::RefusalDelta { index, text } => self.grow_refusal(index, &text),
            StreamEvent::ToolCallStart {
                index,
                call_id,
                name,
            } => self.begin_tool_call(index, call_id, name),
            StreamEvent::ToolCallDelta {
                index,
                call_id,
                name,
                arguments,
            } => self.grow_tool_call(index, call_id, name, &arguments),
            StreamEvent::ToolCallDone { index } => self.close_tool_call(index),
            StreamEvent::MediaStart {
                index,
                kind,
                mime,
                metadata,
            } => self.begin(
                index,
                Partial::Media {
                    kind,
                    mime,
                    metadata,
                    bytes: Vec::new(),
                },
            ),
            StreamEvent::MediaChunk { index, bytes, last } => self.grow_media(
                index,
                &bytes,
                if last {
                    MediaChunkEnd::Last
                } else {
                    MediaChunkEnd::More
                },
            ),
            StreamEvent::MediaMetadata { index, metadata } => {
                self.set_media_metadata(index, metadata)
            }
            StreamEvent::ProviderToolCall {
                index,
                call_id,
                tool,
                input,
            } => self
                .complete(
                    index,
                    Part::ProviderToolCall(ProviderToolCallPart {
                        call_id,
                        tool,
                        input,
                        continuity: None,
                    }),
                )
                .map(Some),
            StreamEvent::ProviderToolResult {
                index,
                call_id,
                tool,
                output,
                citations,
            } => self
                .complete(
                    index,
                    Part::ProviderToolResult(ProviderToolResultPart {
                        call_id,
                        tool,
                        output,
                        citations,
                        continuity: None,
                    }),
                )
                .map(Some),
            StreamEvent::Citation { index, citation } => self.add_citation(index, citation),
            StreamEvent::Part { index, part } => self.complete(index, part).map(Some),
            StreamEvent::Continuity { .. }
            | StreamEvent::SafetyRatings { .. }
            | StreamEvent::Logprobs { .. }
            | StreamEvent::ResponseMetadata { .. } => Ok(None),
            StreamEvent::Usage(usage) => Ok(self.set_usage(usage)),
            StreamEvent::Finish(reason) => {
                self.finished = true;
                self.finish_reason = Some(reason);
                Ok(None)
            }
        }
    }

    fn check_index(&self, event: &StreamEvent) -> Result<()> {
        match event {
            StreamEvent::TextStart { index }
            | StreamEvent::TextDelta { index, .. }
            | StreamEvent::ReasoningStart { index, .. }
            | StreamEvent::ReasoningDelta { index, .. }
            | StreamEvent::RefusalDelta { index, .. }
            | StreamEvent::ToolCallStart { index, .. }
            | StreamEvent::ToolCallDelta { index, .. }
            | StreamEvent::MediaStart { index, .. }
            | StreamEvent::MediaChunk { index, .. }
            | StreamEvent::MediaMetadata { index, .. }
            | StreamEvent::ProviderToolCall { index, .. }
            | StreamEvent::ProviderToolResult { index, .. }
            | StreamEvent::Citation { index, .. }
            | StreamEvent::Part { index, .. }
                if self.complete.contains_key(index) =>
            {
                Err(Error::Codec(format!(
                    "event for a closed part at index {index}"
                )))
            }
            _ => Ok(()),
        }
    }

    fn begin(&mut self, index: u32, partial: Partial) -> Result<Option<Part>> {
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
    fn ensure_part_capacity(&self, index: u32) -> Result<()> {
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

    fn begin_tool_call(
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

    fn add_citation(&mut self, index: u32, citation: Citation) -> Result<Option<Part>> {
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

    fn grow_text(&mut self, index: u32, text: &str) -> Result<Option<Part>> {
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

    fn grow_reasoning(&mut self, index: u32, text: &str) -> Result<Option<Part>> {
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

    fn grow_refusal(&mut self, index: u32, text: &str) -> Result<Option<Part>> {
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

    fn grow_tool_call(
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
    /// # Errors
    ///
    /// Returns a codec error when the index holds a non-tool part or the
    /// accumulated arguments are not valid JSON.
    fn close_tool_call(&mut self, index: u32) -> Result<Option<Part>> {
        let Some(partial) = self.partials.remove(&index) else {
            return Ok(None);
        };
        let Partial::ToolCall {
            call_id,
            name,
            arguments,
        } = partial
        else {
            self.partials.insert(index, partial);
            return Err(Error::Codec(format!(
                "tool call done for a non-tool part at index {index}"
            )));
        };
        let part = Part::ToolCall(ToolCallPart {
            call_id,
            name: ToolName::new(name).map_err(|error| Error::Codec(error.to_string()))?,
            arguments: Self::parse_tool_arguments(&arguments)?,
            continuity: None,
        });
        self.complete(index, part).map(Some)
    }

    /// Replaces the metadata of the media partial at `index` (FR-STREAM-1).
    ///
    /// # Errors
    ///
    /// Returns a codec error when no media partial is open at `index`.
    fn set_media_metadata(&mut self, index: u32, metadata: MediaMetadata) -> Result<Option<Part>> {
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

    fn grow_media(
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

    /// Attaches the continuity token for the part at `index`, including a part
    /// that has already completed.
    /// # Errors
    ///
    /// Returns [`Error::LimitExceeded`] when the token is larger than the
    /// continuity budget, or when the stream as a whole is.
    pub fn attach_continuity(
        &mut self,
        index: u32,
        token: crate::domain::continuity::ContinuityToken,
    ) -> Result<()> {
        self.ensure_part_capacity(index)?;
        self.charge_continuity(token.len())?;
        if let Some(slot) = self
            .complete
            .get_mut(&index)
            .and_then(Self::continuity_slot)
        {
            *slot = Some(token);
        } else {
            self.continuity.insert(index, token);
        }
        Ok(())
    }

    /// Closes every open part and returns the assembled content in index order.
    ///
    /// Does not require a [`StreamEvent::Finish`], so a host can recover partial
    /// content after cancellation or a stream error.
    ///
    /// A part that was still open is returned as what it is: a tool call is
    /// parsed from its arguments, and an argument that is not valid `JSON` fails
    /// the whole call rather than dropping the parts that were already complete.
    /// A host that wants the complete ones anyway calls [`Self::recover`].
    ///
    /// # Errors
    ///
    /// Returns a codec error when accumulated tool arguments are not valid JSON.
    pub fn finish(mut self) -> Result<Accumulated> {
        let (parts, failures) = self.assemble();
        if let Some(failure) = failures.into_iter().next() {
            return Err(failure);
        }
        Ok(Accumulated {
            parts,
            finish_reason: self.finish_reason,
            usage: self.usage,
        })
    }

    /// Closes every open part, keeping the ones that are valid.
    ///
    /// It is [`Self::finish`] for a stream that was cut short: a tool call whose
    /// arguments never finished is dropped, with the reason, and every part before
    /// it is returned. The decision of what to do with a partial answer is the
    /// host's, so this never fails on one.
    #[must_use]
    pub fn recover(mut self) -> (Accumulated, Vec<Error>) {
        let (parts, failures) = self.assemble();
        (
            Accumulated {
                parts,
                finish_reason: self.finish_reason,
                usage: self.usage,
            },
            failures,
        )
    }

    /// Closes the open parts, collecting the ones that cannot be closed.
    fn assemble(&mut self) -> (Vec<Part>, Vec<Error>) {
        let mut parts: BTreeMap<u32, Part> = std::mem::take(&mut self.complete);
        let partials = std::mem::take(&mut self.partials);
        let mut failures = Vec::new();
        for (index, partial) in partials {
            let part = match partial {
                Partial::Text { text, citations } => Some(Part::Text(TextPart {
                    text,
                    citations,
                    continuity: self.continuity.remove(&index),
                })),
                Partial::Reasoning { visibility, text } => Some(Part::Reasoning(ReasoningPart {
                    visibility,
                    text,
                    continuity: self.continuity.remove(&index),
                })),
                Partial::Refusal { text } => Some(Part::Refusal(RefusalPart { text })),
                Partial::ToolCall {
                    call_id,
                    name,
                    arguments,
                } => {
                    let name = ToolName::new(name);
                    match name
                        .map_err(|error| Error::Codec(error.to_string()))
                        .and_then(|name| {
                            Self::parse_tool_arguments(&arguments)
                                .map(|arguments| (name, arguments))
                        }) {
                        Ok((name, arguments)) => Some(Part::ToolCall(ToolCallPart {
                            call_id,
                            name,
                            arguments,
                            continuity: self.continuity.remove(&index),
                        })),
                        Err(error) => {
                            failures.push(error);
                            None
                        }
                    }
                }
                Partial::Media {
                    kind,
                    mime,
                    metadata,
                    bytes,
                } => Some(Part::Media(MediaPart {
                    kind,
                    source: MediaSource::Inline(bytes),
                    mime,
                    metadata,
                })),
            };
            if let Some(part) = part {
                parts.insert(index, part);
            }
        }
        (parts.into_values().collect(), failures)
    }

    fn set_usage(&mut self, usage: Usage) -> Option<Part> {
        self.usage = usage;
        None
    }

    fn parse_tool_arguments(arguments: &str) -> Result<serde_json::Value> {
        if arguments.trim().is_empty() {
            Ok(serde_json::json!({}))
        } else {
            serde_json::from_str(arguments)
                .map_err(|error| Error::Codec(format!("tool arguments: {error}")))
        }
    }

    fn continuity_slot(
        part: &mut Part,
    ) -> Option<&mut Option<crate::domain::continuity::ContinuityToken>> {
        match part {
            Part::Text(part) => Some(&mut part.continuity),
            Part::Reasoning(part) => Some(&mut part.continuity),
            Part::ToolCall(part) => Some(&mut part.continuity),
            Part::ProviderToolCall(part) => Some(&mut part.continuity),
            Part::ProviderToolResult(part) => Some(&mut part.continuity),
            Part::Media(_) | Part::ToolResult(_) | Part::Refusal(_) | Part::Extension(_) => None,
        }
    }

    /// Registers a closed part, after checking that its index may be new.
    ///
    /// # Errors
    ///
    /// Returns [`Error::LimitExceeded`] when the stream already holds as many
    /// parts as its budget allows.
    fn complete(&mut self, index: u32, mut part: Part) -> Result<Part> {
        self.ensure_part_capacity(index)?;
        if let Some(token) = self.continuity.remove(&index) {
            if let Some(slot) = Self::continuity_slot(&mut part) {
                *slot = Some(token);
            }
        }
        self.partials.remove(&index);
        self.complete.insert(index, part.clone());
        Ok(part)
    }

    fn check(&self, bytes: usize) -> Result<()> {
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
    fn charge(&mut self, additional: usize) -> Result<()> {
        let held = check_growth(
            self.held,
            additional,
            self.limits.max_total_bytes,
            "streamed answer",
        )?;
        self.held = held;
        Ok(())
    }

    /// Charges the continuity budget of one token, and the stream total with it.
    fn charge_continuity(&mut self, bytes: usize) -> Result<()> {
        if bytes > self.limits.max_continuity_bytes {
            return Err(Error::LimitExceeded {
                what: "continuity token".to_owned(),
                limit: self.limits.max_continuity_bytes,
            });
        }
        self.charge(bytes)
    }
}

/// Whether an event adds content to the answer, as opposed to closing it or
/// describing it.
///
/// Usage, metadata, continuity and safety ratings may follow a `Finish`; a
/// text delta or a new tool call may not.
fn carries_content(event: &StreamEvent) -> bool {
    match event {
        StreamEvent::TextStart { .. }
        | StreamEvent::TextDelta { .. }
        | StreamEvent::ReasoningStart { .. }
        | StreamEvent::ReasoningDelta { .. }
        | StreamEvent::RefusalDelta { .. }
        | StreamEvent::ToolCallStart { .. }
        | StreamEvent::ToolCallDelta { .. }
        | StreamEvent::ToolCallDone { .. }
        | StreamEvent::MediaStart { .. }
        | StreamEvent::MediaChunk { .. }
        | StreamEvent::ProviderToolCall { .. }
        | StreamEvent::ProviderToolResult { .. }
        | StreamEvent::Part { .. } => true,
        StreamEvent::MediaMetadata { .. }
        | StreamEvent::Citation { .. }
        | StreamEvent::Continuity { .. }
        | StreamEvent::SafetyRatings { .. }
        | StreamEvent::Logprobs { .. }
        | StreamEvent::ResponseMetadata { .. }
        | StreamEvent::Usage(_)
        | StreamEvent::Finish(_) => false,
    }
}
