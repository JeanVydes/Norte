use std::collections::BTreeMap;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};

use crate::domain::continuity::ContinuityFragment;
use crate::domain::logprob::TokenLogprob;
use crate::domain::media::{MediaKind, MediaMetadata, MediaPart, MediaSource, MimeType};
use crate::domain::message::{FinishReason, Message, MessageOrigin, MessageStatus, Usage};
use crate::domain::moderation::SafetyRating;
use crate::domain::part::{
    Citation, Part, ProviderTool, ProviderToolCallPart, ProviderToolResultPart, ReasoningPart,
    ReasoningVisibility, RefusalPart, TextPart, ToolCallPart,
};
use crate::error::{Error, Result};

mod accumulator;
mod budget;
mod fold;

use crate::id::{CallId, GenerationId, ToolName};
use crate::model::{ModelRequest, StreamLimits};
pub use accumulator::collect;
pub use fold::{Accumulated, StreamAccumulator};

/// One event of the model stream. Text, reasoning, tool arguments and media
/// arrive as deltas; continuity fragments remain opaque to core.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "event")]
#[non_exhaustive]
pub enum StreamEvent {
    /// A text part started.
    TextStart {
        /// The index of the part in the message.
        index: u32,
    },
    /// Text arrived.
    TextDelta {
        /// The index of the part in the message.
        index: u32,
        /// The text that arrived.
        text: String,
    },
    /// A reasoning part started.
    ReasoningStart {
        /// The index of the part in the message.
        index: u32,
        /// How much of the reasoning the provider will make available.
        visibility: ReasoningVisibility,
    },
    /// Reasoning arrived.
    ReasoningDelta {
        /// The index of the part in the message.
        index: u32,
        /// The reasoning that arrived.
        text: String,
    },
    /// A partial refusal. The vendor streams it the way it streams text, so it
    /// accumulates into one [`Part::Refusal`] at the part index.
    RefusalDelta {
        /// The index of the part in the message.
        index: u32,
        /// The refusal that arrived.
        text: String,
    },
    /// A tool call started.
    ToolCallStart {
        /// The index of the part in the message.
        index: u32,
        /// The call.
        call_id: CallId,
        /// The tool's name.
        name: String,
    },
    /// A fragment of a tool call's arguments arrived.
    ToolCallDelta {
        /// The index of the part in the message.
        index: u32,
        /// The call the arguments belong to.
        call_id: CallId,
        /// The tool's name, on the deltas that carry it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// The fragment of the arguments document.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        arguments: String,
    },
    /// The tool call at `index` has received its complete arguments.
    ///
    /// Adapters emit it at the wire's tool-block boundary so a host that enables
    /// early tool execution can start the call before the message finishes
    /// (FR-STREAM-4).
    ToolCallDone {
        /// The index of the part in the message.
        index: u32,
    },
    /// A media part started.
    MediaStart {
        /// The index of the part in the message.
        index: u32,
        /// The kind of media.
        kind: MediaKind,
        /// The media's MIME type.
        mime: MimeType,
        /// The descriptive fields the part is created from.
        #[serde(default)]
        metadata: MediaMetadata,
    },
    /// Media bytes arrived.
    MediaChunk {
        /// The index of the part in the message.
        index: u32,
        /// The bytes that arrived in this chunk.
        #[serde(with = "crate::codec::bytes_base64")]
        bytes: Vec<u8>,
        /// Whether the chunk ends the part.
        last: bool,
    },
    /// Replaces the metadata of the in-flight media part at `index`.
    ///
    /// A vendor that streams media also streams the descriptive fields the
    /// container is created from (an audio transcript, a vendor media id) after
    /// the bytes have started, so the adapter settles them here before closing
    /// the part.
    MediaMetadata {
        /// The index of the part in the message.
        index: u32,
        /// The metadata that replaces what the part carried.
        metadata: MediaMetadata,
    },
    /// A tool the provider executed itself was called.
    ProviderToolCall {
        /// The index of the part in the message.
        index: u32,
        /// The call.
        call_id: CallId,
        /// The tool that ran.
        tool: ProviderTool,
        /// The input the vendor sent, kept verbatim.
        input: serde_json::Value,
    },
    /// A tool the provider executed itself returned.
    ProviderToolResult {
        /// The index of the part in the message.
        index: u32,
        /// The call this is the result of.
        call_id: CallId,
        /// The tool that ran.
        tool: ProviderTool,
        /// The output the vendor produced, kept verbatim.
        output: serde_json::Value,
        /// References the provider attached to the result.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        citations: Vec<Citation>,
    },
    /// A citation the vendor attached to the text part at `index`.
    Citation {
        /// The index of the part in the message.
        index: u32,
        /// The citation.
        citation: Citation,
    },
    /// A part the adapter could not express as deltas.
    Part {
        /// The index of the part in the message.
        index: u32,
        /// The part.
        part: Part,
    },
    /// Continuity material for the part at `index`.
    Continuity {
        /// The index of the part in the message.
        index: u32,
        /// The fragment, opaque to core.
        fragment: ContinuityFragment,
    },
    /// The vendor's moderation labels for a generated candidate. Informational:
    /// the neutral model never gates on them (see [`SafetyRating`]).
    SafetyRatings {
        /// The ratings, as the provider reported them.
        ratings: Vec<SafetyRating>,
    },
    /// The log probabilities of the tokens streamed for the part at `index`.
    /// Informational: the accumulator drops the event, so the committed parts
    /// and the reconstructed prefix are the same whether or not the turn asked
    /// for them; only the request digest records that it did (FR-LP-2). See
    /// [`TokenLogprob`].
    Logprobs {
        /// The index of the part in the message.
        index: u32,
        /// One entry per token, in the order the provider reported them.
        entries: Vec<TokenLogprob>,
    },
    /// The usage the provider reported.
    Usage(Usage),
    /// Metadata observed from the provider response and shared transport.
    ResponseMetadata {
        /// The HTTP status, when the response headers arrived.
        http_status: Option<u16>,
        /// Connection retries made before the response, when known.
        retry_count: Option<u32>,
        /// The model name echoed by the provider's response schema.
        resolved_model: Option<String>,
        /// The id the provider gave this request, when it gave one. On the
        /// wire it is a response header, not a body field, so it is the same
        /// for every event of the call.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider_request_id: Option<String>,
        /// The id the provider gave the response it produced: the `id` of the
        /// envelope, distinct from the per-item ids inside it. It is usually
        /// known only once the response has started, so it may arrive on a
        /// later metadata event than the request id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider_response_id: Option<String>,
        /// The provider's conversation or session resource id, when the
        /// response envelope exposes one. Hosts own these resources and may
        /// need this id to continue or delete them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider_conversation_id: Option<String>,
    },
    /// Why the provider stopped generating.
    Finish(FinishReason),
}

#[cfg(test)]
#[path = "../../tests/unit/stream/mod.rs"]
mod tests;
