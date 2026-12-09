//! The decoder's state, and how one frame moves it.
//!
//! The state is what the wire has said so far: one entry per block index, the
//! stop reason, and the usage payload. Every entry is bounded by the budget the
//! decoder was built with ([`Limits`]), because the accumulator's limits apply
//! to the parts it closes, not to what the decoder holds between frames: a
//! stream of many small, individually valid deltas would otherwise grow this
//! state without end.

mod budget;
mod closing;
mod opening;
mod reasoning;
mod values;

use std::collections::{BTreeMap, BTreeSet};

use norte_core::{CallId, Result, StreamEvent, Usage};
use norte_http::Quirks;
use norte_http::eventstream::EventStreamMessage;
use serde_json::Value;

use crate::continuity::BedrockContinuity;
use crate::converse::types::events::Event;
use crate::converse::types::response::{self, decode_error};

use self::budget::Budget;
pub use self::budget::Limits;
use self::values::finish_reason;

/// The state of one open content block.
///
/// Its `Debug` names the kind and nothing else: a reasoning block holds signed
/// text and encrypted bytes, and a log is not where those belong. The neutral
/// `StreamEvent`s carry what a host may see; this is the decoder's own state.
#[derive(Clone)]
pub(super) enum BlockState {
    /// A text block.
    Text,
    /// A reasoning block: visible, signed, or redacted, with what it has.
    Reasoning {
        text: String,
        signature: String,
        redacted: Vec<u8>,
    },
    /// A tool call, by its vendor id.
    ToolCall { call_id: CallId, vendor_id: String },
    /// A provider-executed tool call, kept whole as the vendor sent it.
    Provider(Value),
    /// An image the model produced, kept whole as the vendor sent it.
    Image(Value),
    /// A tool result the provider streamed, kept whole.
    ToolResult(Value),
}

impl std::fmt::Debug for BlockState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text => formatter.write_str("Text"),
            Self::Reasoning {
                text,
                signature,
                redacted,
            } => formatter
                .debug_struct("Reasoning")
                .field("text_len", &text.len())
                .field("signature_len", &signature.len())
                .field("redacted_len", &redacted.len())
                .finish(),
            Self::ToolCall { call_id, .. } => formatter
                .debug_struct("ToolCall")
                .field("call_id", call_id)
                .finish_non_exhaustive(),
            Self::Provider(_) => formatter.write_str("Provider(<opaque>)"),
            Self::Image(_) => formatter.write_str("Image(<opaque>)"),
            Self::ToolResult(_) => formatter.write_str("ToolResult(<opaque>)"),
        }
    }
}

/// What the stream has said so far.
#[derive(Clone, Debug)]
pub(super) struct Decoder {
    continuity: BedrockContinuity,
    blocks: BTreeMap<u32, BlockState>,
    /// The indices that closed, so one cannot be reopened.
    closed: BTreeSet<u32>,
    /// Whether `messageStart` arrived.
    started: bool,
    /// Why the model stopped, once `messageStop` arrived.
    stop_reason: Option<String>,
    /// Whether `messageStop` arrived: nothing new may follow it.
    stopped: bool,
    /// The usage payload, merged as it arrives.
    reported: Value,
    usage_aliases: Option<BTreeMap<String, String>>,
    budget: Budget,
}

impl Decoder {
    pub(super) fn with_limits(
        continuity: BedrockContinuity,
        quirks: &Quirks,
        limits: Limits,
    ) -> Self {
        let usage_aliases = quirks.iter().find_map(|quirk| match quirk {
            norte_http::Quirk::UsageFieldAliases { fields } => Some(fields.clone()),
            _ => None,
        });
        Self {
            continuity,
            blocks: BTreeMap::new(),
            closed: BTreeSet::new(),
            started: false,
            stop_reason: None,
            stopped: false,
            reported: Value::Object(serde_json::Map::new()),
            usage_aliases,
            budget: Budget::new(limits),
        }
    }

    pub(super) fn decode(&mut self, message: &EventStreamMessage) -> Result<Vec<StreamEvent>> {
        let event = response::event(message)?;
        if self.stopped && event.carries_content() {
            return Err(decode_error("content after the stream's messageStop"));
        }
        match event {
            Event::MessageStart => self.message_start(),
            Event::ContentBlockStart(start) => self.block_start(&start),
            Event::ContentBlockDelta(delta) => self.block_delta(&delta),
            Event::ContentBlockStop(stop) => self.block_stop(stop.content_block_index),
            Event::MessageStop(stop) => self.message_stop(&stop.stop_reason),
            Event::Metadata(metadata) => Ok(self.metadata(&metadata)),
        }
    }

    /// The first event of a response, once.
    fn message_start(&mut self) -> Result<Vec<StreamEvent>> {
        if self.started {
            return Err(decode_error("messageStart arrived twice"));
        }
        self.started = true;
        Ok(Vec::new())
    }

    /// The end of the model's answer: the finish is emitted here, and
    /// `metadata` may still follow it with usage and metrics, which the
    /// pipeline keeps after a finish.
    ///
    /// A block still open at the stop is not closed by it: the wire's
    /// lifecycle closes every block before it stops, so an open one means the
    /// answer was cut. Its content stays as partial events the host can
    /// recover, and a tool call among them is never marked done: what arrived
    /// is not a call with complete arguments.
    fn message_stop(&mut self, reason: &str) -> Result<Vec<StreamEvent>> {
        if self.stopped {
            return Err(decode_error("messageStop arrived twice"));
        }
        self.stopped = true;
        self.stop_reason = Some(reason.to_owned());
        Ok(vec![StreamEvent::Finish(finish_reason(Some(reason)))])
    }

    /// Usage and metrics, which follow the end of the message.
    ///
    /// The neutral vocabulary has no field for the provider's own measurements
    /// (its latency, say), and [`Usage::vendor`](norte_core::Usage::vendor) is
    /// exactly where a vendor's unmodelled extras survive: they are kept there
    /// verbatim, under their own key, rather than dropped or summed into a
    /// counter they are not.
    fn metadata(
        &mut self,
        metadata: &crate::converse::types::events::Metadata,
    ) -> Vec<StreamEvent> {
        let mut reported = false;
        if let Some(metrics) = &metadata.metrics {
            if let Some(object) = self.reported.as_object_mut() {
                object.insert("metrics".to_owned(), metrics.clone());
            }
            reported = true;
        }
        if let Some(usage) = &metadata.usage {
            norte_core::wire::merge(&mut self.reported, usage);
            reported = true;
        }
        if reported {
            self.usage()
                .map(|usage| vec![StreamEvent::Usage(usage)])
                .unwrap_or_default()
        } else {
            Vec::new()
        }
    }

    /// Refuses a start for a block that is open or already closed.
    pub(super) fn open(&mut self, index: u32) -> Result<()> {
        if self.closed.contains(&index) || self.blocks.contains_key(&index) {
            return Err(decode_error(&format!(
                "block {index} started while it was already open or closed"
            )));
        }
        self.budget.part(index)?;
        Ok(())
    }

    /// The usage the provider reported, reading the counters it models and
    /// keeping the rest under their own keys.
    ///
    /// # Errors
    ///
    /// Returns a codec error when the reported counters cannot be normalized,
    /// which is a provider that sent an impossible total.
    fn usage(&self) -> Result<Usage> {
        super::metadata::usage_of(&self.reported, self.usage_aliases.as_ref())
    }
}

/// What a block is, for an error that has to say it.
pub(super) fn kind_of(state: &BlockState) -> &'static str {
    match state {
        BlockState::Text => "text",
        BlockState::Reasoning { .. } => "reasoning",
        BlockState::ToolCall { .. } => "a tool call",
        BlockState::Provider(_) => "a provider tool call",
        BlockState::Image(_) => "an image",
        BlockState::ToolResult(_) => "a tool result",
    }
}
