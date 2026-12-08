//! Reading a vendor's reasoning out of a `Chat Completions` delta.
//!
//! The reference wire streams it in a field of its own, but a compatible vendor
//! may keep it in another field, in a list of blocks, in a block type inside the
//! content list, or inline in the text between tags. Which one it is, is a
//! [`Quirk::ReasoningFormat`] the host declared; this module is the one place
//! that turns it into text, and the only state it keeps across chunks is whether
//! an inline tag is still open.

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
        }
    }

    /// Reads one delta, splitting text from reasoning.
    pub(super) fn read(&mut self, delta: &Value) -> Reads {
        // The tags borrow from the format, and `tagged` needs `self` mutably for
        // the open-tag state, so the text is split first and the markers are
        // read from the clone the enum's own `Clone` gives.
        let content = opt_str(delta, "content").unwrap_or_default();
        match self.format.clone() {
            Some(ReasoningFormat::InlineTags { opening, closing }) => {
                self.tagged(content, &opening, &closing)
            }
            format => Reads {
                text: opt_str(delta, "content").map(ToOwned::to_owned),
                reasoning: blocks(delta, format.as_ref()),
            },
        }
    }

    /// Splits `text` into what is outside the tags and what is inside, carrying
    /// an open tag across chunks: a stream may split `<thinking>` anywhere.
    fn tagged(&mut self, text: &str, opening: &str, closing: &str) -> Reads {
        let mut reads = Reads::default();
        let (mut outside, mut inside) = (String::new(), String::new());
        let mut rest = text;
        loop {
            let (open, marker) = if self.tag_open {
                (true, closing)
            } else {
                (false, opening)
            };
            let Some(at) = rest.find(marker) else {
                if open {
                    inside.push_str(rest);
                } else {
                    outside.push_str(rest);
                }
                break;
            };
            let (head, tail) = rest.split_at(at);
            if open {
                inside.push_str(head);
            } else {
                outside.push_str(head);
            }
            self.tag_open = !open;
            rest = tail.get(marker.len()..).unwrap_or_default();
        }
        reads.text = (!outside.is_empty()).then_some(outside);
        reads.reasoning = (!inside.is_empty()).then_some(inside).into_iter().collect();
        reads
    }
}

/// The reasoning a delta carries in a field of its own.
fn blocks(delta: &Value, format: Option<&ReasoningFormat>) -> Vec<String> {
    let texts: Vec<String> = match format {
        Some(ReasoningFormat::Field { name }) => opt_str(delta, name)
            .map(ToOwned::to_owned)
            .into_iter()
            .collect(),
        Some(ReasoningFormat::Structured { field }) => entries(delta, field, |_| true)
            .filter_map(|block| opt_str(block, "text"))
            .map(ToOwned::to_owned)
            .collect(),
        Some(ReasoningFormat::ContentBlocks { block_type }) => entries(delta, "content", |block| {
            opt_str(block, "type") == Some(block_type.as_str())
        })
        .filter_map(|block| opt_str(block, "text"))
        .map(ToOwned::to_owned)
        .collect(),
        // The tags are the text itself, handled by `tagged`.
        Some(ReasoningFormat::InlineTags { .. }) => Vec::new(),
        None => opt_str(delta, "reasoning_content")
            .or_else(|| opt_str(delta, "reasoning"))
            .map(ToOwned::to_owned)
            .into_iter()
            .collect(),
    };
    texts.into_iter().filter(|text| !text.is_empty()).collect()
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
