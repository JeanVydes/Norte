//! Closing a stream: the open parts become neutral parts, or the reasons they
//! could not.
//!
//! A stream that ended normally must close every part; one that was cut short
//! keeps the parts that are valid and reports the rest, because the decision of
//! what to do with a partial answer is the host's.

use super::partial::Partial;
use super::{
    Accumulated, BTreeMap, Error, MediaPart, MediaSource, Part, ReasoningPart, RefusalPart, Result,
    StreamAccumulator, TextPart, ToolCallPart, ToolName,
};

impl StreamAccumulator {
    /// Closes every open part and returns the assembled content in index order.
    ///
    /// Does not require a [`StreamEvent::Finish`](norte_core::StreamEvent), so a
    /// host can recover partial content after cancellation or a stream error.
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
    /// arguments never finished is dropped, with the reason, and every part
    /// before it is returned. The decision of what to do with a partial answer
    /// is the host's, so this never fails on one.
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
                    continuity: self.take_detached_continuity(index),
                })),
                Partial::Reasoning { visibility, text } => Some(Part::Reasoning(ReasoningPart {
                    visibility,
                    text,
                    continuity: self.take_detached_continuity(index),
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
                            parse_arguments(&arguments).map(|arguments| (name, arguments))
                        }) {
                        Ok((name, arguments)) => Some(Part::ToolCall(ToolCallPart {
                            call_id,
                            name,
                            arguments,
                            continuity: self.take_detached_continuity(index),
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
}

/// The arguments a tool call accumulated, as the document they are.
///
/// An empty buffer is an empty object: a call with no arguments is valid, and
/// the vendor sent nothing to parse.
pub(super) fn parse_arguments(arguments: &str) -> Result<serde_json::Value> {
    if arguments.trim().is_empty() {
        Ok(serde_json::json!({}))
    } else {
        serde_json::from_str(arguments)
            .map_err(|error| Error::Codec(format!("tool arguments: {error}")))
    }
}
