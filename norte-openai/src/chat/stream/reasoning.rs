//! Reading a vendor's reasoning out of a `Chat Completions` delta.
//!
//! The reference wire streams it in a field of its own, but a compatible vendor
//! may keep it in another field, in a list of blocks, in a block type inside the
//! content list, or inline in the text between tags. Which one it is, is a
//! [`Quirk::ReasoningFormat`] the host declared; this module is the one place
//! that turns it into text.
//!
//! The inline-tag form is the stateful one: a marker may be split across
//! chunks, so the reader keeps a bounded tail that could still be the start of
//! one, and releases it once the next chunk says it is not.

use norte_http::{Quirk, Quirks, ReasoningFormat};
use serde_json::Value;

/// What one delta carried, already separated.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Reads {
    /// The text outside any reasoning.
    pub text: Option<String>,
    /// The reasoning, one entry per block that the delta completed.
    pub reasoning: Vec<String>,
    /// Vendor blocks of the reasoning list that carry no text of their own (an
    /// encrypted signature, an id, a format): kept whole so a later turn can
    /// replay them instead of losing what they hold.
    pub opaque: Vec<Value>,
    /// Paired `(text, raw_block)` entries for `Structured` reasoning blocks that
    /// carry visible text alongside vendor continuity metadata, emitted as a
    /// single `Full` reasoning part with continuity instead of duplicating.
    pub structured_text: Vec<(String, Value)>,
}

impl Reads {
    /// Whether anything at all was read.
    pub(super) fn is_empty(&self) -> bool {
        self.text.is_none()
            && self.reasoning.is_empty()
            && self.opaque.is_empty()
            && self.structured_text.is_empty()
    }
}

/// Reads reasoning in the shape this wire uses.
#[derive(Clone, Debug)]
pub(super) struct ReasoningReader {
    format: Option<ReasoningFormat>,
    /// Whether an inline reasoning tag was opened and not yet closed.
    tag_open: bool,
    /// The tail held back because it may be the start of the next marker.
    held: String,
}

impl ReasoningReader {
    /// A reader for the shape `quirks` declares.
    pub(super) fn new(quirks: &Quirks) -> Self {
        let format = quirks.iter().find_map(|quirk| match quirk {
            Quirk::ReasoningFormat(format) => Some(format.clone()),
            _ => None,
        });
        Self {
            format,
            tag_open: false,
            held: String::new(),
        }
    }

    /// Reads one delta, splitting text from reasoning.
    pub(super) fn read(&mut self, delta: &Value) -> Reads {
        match self.format.clone() {
            Some(ReasoningFormat::InlineTags { opening, closing }) => {
                let content = norte_core::wire::opt_str(delta, "content").unwrap_or_default();
                self.tagged(content, &opening, &closing)
            }
            format => blocks(delta, format.as_ref()),
        }
    }

    /// Releases what the tag scan held back, at the end of the stream.
    ///
    /// A tail is held only because the next chunk might complete a marker. When
    /// there is no next chunk, it is ordinary content and belongs to whichever
    /// side the open tag says it is on.
    pub(super) fn finish(&mut self) -> Reads {
        let held = std::mem::take(&mut self.held);
        if held.is_empty() {
            return Reads::default();
        }
        if self.tag_open {
            Reads {
                reasoning: vec![held],
                ..Reads::default()
            }
        } else {
            Reads {
                text: Some(held),
                ..Reads::default()
            }
        }
    }

    /// Splits `text` into what is outside the tags and what is inside, across
    /// chunks.
    ///
    /// An empty marker would never advance the scan, so it is refused rather
    /// than looped on: the profile that declared it is the thing to fix.
    fn tagged(&mut self, text: &str, opening: &str, closing: &str) -> Reads {
        if opening.is_empty() || closing.is_empty() {
            return Reads {
                text: Some(text.to_owned()),
                ..Reads::default()
            };
        }
        let mut buffer = std::mem::take(&mut self.held);
        buffer.push_str(text);
        let (mut outside, mut inside) = (String::new(), String::new());
        let mut rest = buffer.as_str();
        loop {
            let marker = if self.tag_open { closing } else { opening };
            if let Some(at) = rest.find(marker) {
                let (head, tail) = rest.split_at(at);
                if self.tag_open {
                    inside.push_str(head);
                } else {
                    outside.push_str(head);
                }
                self.tag_open = !self.tag_open;
                rest = tail.get(marker.len()..).unwrap_or_default();
            } else {
                // The tail may be the beginning of the marker, split across
                // chunks: hold back its longest suffix that is a prefix of it,
                // and release the rest now.
                let (ready, held) = split_partial(rest, marker);
                if self.tag_open {
                    inside.push_str(ready);
                } else {
                    outside.push_str(ready);
                }
                self.held.clear();
                self.held.push_str(held);
                break;
            }
        }
        Reads {
            text: (!outside.is_empty()).then_some(outside),
            reasoning: (!inside.is_empty()).then_some(inside).into_iter().collect(),
            ..Reads::default()
        }
    }
}

/// Splits `text` into the part that cannot be a marker prefix and the suffix
/// that still could be.
///
/// The suffix is the longest one that is a proper prefix of `marker`: a whole
/// marker would have been found by `find`, so only an incomplete one is held.
fn split_partial<'a>(text: &'a str, marker: &str) -> (&'a str, &'a str) {
    let longest = text
        .char_indices()
        .map(|(at, _)| at)
        .chain(std::iter::once(text.len()))
        .find(|at| {
            text.get(*at..)
                .is_some_and(|tail| !tail.is_empty() && marker.starts_with(tail))
        })
        .unwrap_or(text.len());
    text.split_at(longest)
}

/// What a delta carries: visible text, and reasoning.
///
/// The two are independent: a wire may put reasoning in a field of its own and
/// keep the answer in `content`, and a marker that names one never silences the
/// other.
fn blocks(delta: &Value, format: Option<&ReasoningFormat>) -> Reads {
    let text = norte_core::wire::opt_str(delta, "content").map(ToOwned::to_owned);
    match format {
        Some(ReasoningFormat::Field { name }) => Reads {
            text,
            reasoning: norte_core::wire::opt_str(delta, name)
                .filter(|reasoning| !reasoning.is_empty())
                .map(ToOwned::to_owned)
                .into_iter()
                .collect(),
            ..Reads::default()
        },
        Some(ReasoningFormat::Structured { field }) => {
            // Keep visible-text blocks paired with their raw JSON so the stream
            // emits one `Full` reasoning part carrying its continuity token
            // rather than duplicating it as a separate `Redacted` part.
            let mut structured_text = Vec::new();
            let mut opaque = Vec::new();
            for block in entries(delta, field, |_| true) {
                match norte_core::wire::opt_str(block, "text").filter(|part| !part.is_empty()) {
                    Some(part) => structured_text.push((part.to_owned(), block.clone())),
                    None => opaque.push(block.clone()),
                }
            }
            Reads {
                text,
                reasoning: Vec::new(),
                opaque,
                structured_text,
            }
        }
        Some(ReasoningFormat::ContentBlocks { block_type }) => {
            let content = delta.get("content").and_then(Value::as_array);
            let (reasoning, text): (Vec<_>, Vec<_>) = content
                .into_iter()
                .flatten()
                .map(|block| {
                    (
                        norte_core::wire::opt_str(block, "type") == Some(block_type.as_str()),
                        norte_core::wire::opt_str(block, "text").unwrap_or_default(),
                    )
                })
                .filter(|(_, text)| !text.is_empty())
                .fold(
                    (Vec::new(), Vec::new()),
                    |(mut reasoning, mut text), (is_reasoning, part)| {
                        if is_reasoning {
                            reasoning.push(part.to_owned());
                        } else {
                            text.push(part.to_owned());
                        }
                        (reasoning, text)
                    },
                );
            Reads {
                text: (!text.is_empty()).then(|| text.concat()),
                reasoning,
                ..Reads::default()
            }
        }
        Some(ReasoningFormat::InlineTags { .. }) => Reads::default(),
        None => Reads {
            text,
            reasoning: norte_core::wire::opt_str(delta, "reasoning_content")
                .or_else(|| norte_core::wire::opt_str(delta, "reasoning"))
                .map(ToOwned::to_owned)
                .into_iter()
                .collect(),
            ..Reads::default()
        },
    }
}

/// The entries of the array at `field` that `keep` selects.
fn entries<'a>(
    delta: &'a Value,
    field: &str,
    keep: impl Fn(&Value) -> bool,
) -> impl Iterator<Item = &'a Value> {
    delta
        .get(field)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(move |block| keep(block))
}

#[cfg(test)]
#[path = "reasoning_tests.rs"]
mod tests;
