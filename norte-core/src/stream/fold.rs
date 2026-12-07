//! Folding stream events into message parts, bounded by the stream limits.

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
        }
    }

    /// Applies one event, returning the part it completed, if any.
    ///
    /// # Errors
    ///
    /// Returns a codec error for an event that does not suit the part it targets,
    /// restarts an open part or overwrites a closed part, and
    /// [`Error::LimitExceeded`] once a partial part exceeds its byte budget.
    pub fn apply(&mut self, event: StreamEvent) -> Result<Option<Part>> {
        self.check_index(&event)?;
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
            } => Ok(Some(self.complete(
                index,
                Part::ProviderToolCall(ProviderToolCallPart {
                    call_id,
                    tool,
                    input,
                    continuity: None,
                }),
            ))),
            StreamEvent::ProviderToolResult {
                index,
                call_id,
                tool,
                output,
                citations,
            } => Ok(Some(self.complete(
                index,
                Part::ProviderToolResult(ProviderToolResultPart {
                    call_id,
                    tool,
                    output,
                    citations,
                    continuity: None,
                }),
            ))),
            StreamEvent::Citation { index, citation } => self.add_citation(index, citation),
            StreamEvent::Part { index, part } => Ok(Some(self.complete(index, part))),
            StreamEvent::Continuity { .. }
            | StreamEvent::SafetyRatings { .. }
            | StreamEvent::Logprobs { .. }
            | StreamEvent::ResponseMetadata { .. } => Ok(None),
            StreamEvent::Usage(usage) => Ok(self.set_usage(usage)),
            StreamEvent::Finish(reason) => {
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
        self.partials.insert(index, partial);
        Ok(None)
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
        let grown = match self.partials.entry(index).or_insert_with(|| Partial::Text {
            text: String::new(),
            citations: Vec::new(),
        }) {
            Partial::Text { text: held, .. } => {
                check_growth(held.len(), text.len(), limit, "streamed part")?;
                held.push_str(text);
                held.len()
            }
            other => {
                return Err(Error::Codec(format!(
                    "text delta for a non-text part: {other:?}"
                )));
            }
        };
        self.check(grown)?;
        Ok(None)
    }

    fn grow_reasoning(&mut self, index: u32, text: &str) -> Result<Option<Part>> {
        let limit = self.limits.max_part_bytes;
        let grown = match self
            .partials
            .entry(index)
            .or_insert_with(|| Partial::Reasoning {
                visibility: ReasoningVisibility::Full,
                text: String::new(),
            }) {
            Partial::Reasoning { text: held, .. } => {
                check_growth(held.len(), text.len(), limit, "streamed part")?;
                held.push_str(text);
                held.len()
            }
            other => {
                return Err(Error::Codec(format!(
                    "reasoning delta for a non-reasoning part: {other:?}"
                )));
            }
        };
        self.check(grown)?;
        Ok(None)
    }

    fn grow_refusal(&mut self, index: u32, text: &str) -> Result<Option<Part>> {
        let limit = self.limits.max_part_bytes;
        let grown = match self
            .partials
            .entry(index)
            .or_insert_with(|| Partial::Refusal {
                text: String::new(),
            }) {
            Partial::Refusal { text: held } => {
                check_growth(held.len(), text.len(), limit, "streamed part")?;
                held.push_str(text);
                held.len()
            }
            other => {
                return Err(Error::Codec(format!(
                    "refusal delta for a non-refusal part: {other:?}"
                )));
            }
        };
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
        let grown = match self
            .partials
            .entry(index)
            .or_insert_with(|| Partial::ToolCall {
                call_id,
                name: String::new(),
                arguments: String::new(),
            }) {
            Partial::ToolCall {
                call_id: held_id,
                name: held_name,
                arguments: held_arguments,
            } => {
                if *held_id != call_id {
                    return Err(Error::Codec(format!(
                        "tool call id changed mid-stream at index {index}"
                    )));
                }
                let current = check_growth(
                    held_name.len(),
                    held_arguments.len(),
                    limit,
                    "streamed part",
                )?;
                let with_name = check_growth(
                    current,
                    name.as_ref().map_or(0, String::len),
                    limit,
                    "streamed part",
                )?;
                let next = check_growth(with_name, arguments.len(), limit, "streamed part")?;
                if let Some(name) = name {
                    held_name.push_str(&name);
                }
                held_arguments.push_str(arguments);
                next
            }
            other => {
                return Err(Error::Codec(format!(
                    "tool call delta for a non-tool part: {other:?}"
                )));
            }
        };
        self.check(grown)?;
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
        Ok(Some(self.complete(index, part)))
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
        match self.partials.entry(index).or_insert(Partial::Media {
            kind: MediaKind::Document,
            mime: MimeType::new("application/octet-stream")?,
            metadata: MediaMetadata::default(),
            bytes: Vec::new(),
        }) {
            Partial::Media {
                kind,
                mime,
                metadata,
                bytes: held,
            } => {
                check_growth(held.len(), bytes.len(), limit, "streamed media")?;
                held.extend_from_slice(bytes);
                if last.is_last() {
                    let part = Part::Media(MediaPart {
                        kind: *kind,
                        source: MediaSource::Inline(std::mem::take(held)),
                        mime: mime.clone(),
                        metadata: metadata.clone(),
                    });
                    return Ok(Some(self.complete(index, part)));
                }
                Ok(None)
            }
            other => Err(Error::Codec(format!(
                "media chunk for a non-media part: {other:?}"
            ))),
        }
    }

    /// Attaches the continuity token for the part at `index`, including a part
    /// that has already completed.
    pub fn attach_continuity(
        &mut self,
        index: u32,
        token: crate::domain::continuity::ContinuityToken,
    ) {
        if let Some(slot) = self
            .complete
            .get_mut(&index)
            .and_then(Self::continuity_slot)
        {
            *slot = Some(token);
        } else {
            self.continuity.insert(index, token);
        }
    }

    /// Closes every open part and returns the assembled content in index order.
    ///
    /// Does not require a [`StreamEvent::Finish`], so a host can recover partial
    /// content after cancellation or a stream error.
    ///
    /// # Errors
    ///
    /// Returns a codec error when accumulated tool arguments are not valid JSON.
    pub fn finish(mut self) -> Result<Accumulated> {
        let mut parts: BTreeMap<u32, Part> = std::mem::take(&mut self.complete);
        let partials = std::mem::take(&mut self.partials);
        for (index, partial) in partials {
            let part = match partial {
                Partial::Text { text, citations } => Part::Text(TextPart {
                    text,
                    citations,
                    continuity: self.continuity.remove(&index),
                }),
                Partial::Reasoning { visibility, text } => Part::Reasoning(ReasoningPart {
                    visibility,
                    text,
                    continuity: self.continuity.remove(&index),
                }),
                Partial::Refusal { text } => Part::Refusal(RefusalPart { text }),
                Partial::ToolCall {
                    call_id,
                    name,
                    arguments,
                } => Part::ToolCall(ToolCallPart {
                    call_id,
                    name: ToolName::new(name).map_err(|error| Error::Codec(error.to_string()))?,
                    arguments: Self::parse_tool_arguments(&arguments)?,
                    continuity: self.continuity.remove(&index),
                }),
                Partial::Media {
                    kind,
                    mime,
                    metadata,
                    bytes,
                } => Part::Media(MediaPart {
                    kind,
                    source: MediaSource::Inline(bytes),
                    mime,
                    metadata,
                }),
            };
            parts.insert(index, part);
        }
        Ok(Accumulated {
            parts: parts.into_values().collect(),
            finish_reason: self.finish_reason,
            usage: self.usage,
        })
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

    fn complete(&mut self, index: u32, mut part: Part) -> Part {
        if let Some(token) = self.continuity.remove(&index) {
            if let Some(slot) = Self::continuity_slot(&mut part) {
                *slot = Some(token);
            }
        }
        self.partials.remove(&index);
        self.complete.insert(index, part.clone());
        part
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
}

fn check_growth(current: usize, additional: usize, limit: usize, what: &str) -> Result<usize> {
    let grown = current
        .checked_add(additional)
        .ok_or_else(|| Error::LimitExceeded {
            what: what.to_owned(),
            limit,
        })?;
    if grown > limit {
        return Err(Error::LimitExceeded {
            what: what.to_owned(),
            limit,
        });
    }
    Ok(grown)
}
