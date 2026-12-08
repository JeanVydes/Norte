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

use crate::json::opt_str;

/// What one delta carried, already separated.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Reads {
    /// The text outside any reasoning.
    pub text: Option<String>,
    /// The reasoning, one entry per block that the delta completed.
    pub reasoning: Vec<String>,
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
        let content = opt_str(delta, "content").unwrap_or_default();
        match self.format.clone() {
            Some(ReasoningFormat::InlineTags { opening, closing }) => {
                self.tagged(content, &opening, &closing)
            }
            format => blocks(delta, format.as_ref()),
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
                reasoning: Vec::new(),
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
fn blocks(delta: &Value, format: Option<&ReasoningFormat>) -> Reads {
    match format {
        Some(ReasoningFormat::Field { name }) => Reads {
            text: opt_str(delta, name).map(ToOwned::to_owned),
            reasoning: Vec::new(),
        },
        Some(ReasoningFormat::Structured { field }) => Reads {
            text: None,
            reasoning: entries(delta, field, |_| true)
                .filter_map(|block| opt_str(block, "text"))
                .filter(|text| !text.is_empty())
                .map(ToOwned::to_owned)
                .collect(),
        },
        Some(ReasoningFormat::ContentBlocks { block_type }) => {
            let content = delta.get("content").and_then(Value::as_array);
            let (reasoning, text): (Vec<_>, Vec<_>) = content
                .into_iter()
                .flatten()
                .map(|block| {
                    (
                        opt_str(block, "type") == Some(block_type.as_str()),
                        opt_str(block, "text").unwrap_or_default(),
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
            }
        }
        Some(ReasoningFormat::InlineTags { .. }) => Reads::default(),
        None => Reads {
            text: opt_str(delta, "content").map(ToOwned::to_owned),
            reasoning: opt_str(delta, "reasoning_content")
                .or_else(|| opt_str(delta, "reasoning"))
                .map(ToOwned::to_owned)
                .into_iter()
                .collect(),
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
