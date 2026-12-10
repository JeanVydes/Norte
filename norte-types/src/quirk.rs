use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

mod payload;
mod set;

pub use payload::{
    FieldValue, MaxTokensField, ReasoningFormat, ReasoningReplay, StreamFraming, StreamTermination,
    StreamUsageMode, ThinkingControl, ToolArgumentsFormat,
};
pub use set::Quirks;

/// A known deviation from the expected behavior of a wire protocol.
///
/// Model parameter support belongs in capabilities. Quirks describe how an
/// adapter must accommodate an endpoint or model's deviation from its wire.
///
/// A host declares applicable deviations on the
/// `VendorProfile`. Adapters omit automatic behavior
/// where safe and return typed capability errors for explicitly requested
/// incompatible features, including features supplied through extensions.
///
/// Each quirk must be declared by the host and supported by the selected adapter.
/// Adapter constructors reject quirks that have no meaning for their wire,
/// except [`Quirk::Host`]: a host's own quirk is data the adapters ignore, so it
/// is always accepted and never changes a request.
///
/// The variants carry data instead of naming a vendor: a wire that streams its
/// reasoning in a `reasoning_content` field and one that streams it in
/// `reasoning_details` differ in a value, not in a type, so no adapter ever
/// needs an `if provider == ...`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Quirk {
    /// The wire does not accept a request to include token usage in the stream.
    /// Omit the automatic usage request.
    NoStreamUsage,
    /// The wire does not accept a session-scoped prompt cache key. Omit the
    /// automatic key and reject an explicit extension that tries to add one.
    NoPromptCacheKey,
    /// The wire does not accept explicit prompt cache boundary markers. Omit
    /// automatic markers and reject an extension that tries to add one.
    NoPromptCacheBreakpoints,
    /// The wire has no `developer` role, so an instruction is written as the
    /// `system` one.
    NoDeveloperRole,
    /// The wire rejects an assistant turn whose content is empty, even when it
    /// carries tool calls.
    AssistantContentRequired,
    /// The wire rejects a tool result that does not repeat the tool's name.
    ToolResultNameRequired,
    /// The wire spells the output limit under another field.
    MaxTokensField(MaxTokensField),
    /// The wire controls thinking with its own object, not a neutral field.
    ThinkingControl(ThinkingControl),
    /// The wire's effort levels are not the neutral ones; the map renames them.
    ReasoningEffortMap(BTreeMap<String, String>),
    /// How the wire represents reasoning.
    ReasoningFormat(ReasoningFormat),
    /// When the wire needs earlier reasoning sent back.
    ReasoningReplay(ReasoningReplay),
    /// The wire may omit the index of a tool call, so calls are matched by id.
    ToolCallIndexOptional,
    /// The wire formats tool arguments differently from a `JSON` string.
    ToolCallArgumentsFormat(ToolArgumentsFormat),
    /// Where the wire keeps the opaque material of a tool call, as a path
    /// inside the call object (for example `extra_content.google`).
    ToolCallContinuityField {
        /// The path from the call object to the opaque value.
        path: String,
    },
    /// How the wire frames its stream.
    StreamFraming(StreamFraming),
    /// How the wire says the stream ended.
    StreamTermination(StreamTermination),
    /// How the wire reports usage in a stream.
    StreamUsageMode(StreamUsageMode),
    /// Usage counters the wire names differently; the map is vendor name to
    /// neutral name.
    UsageFieldAliases {
        /// Vendor field to neutral field.
        fields: BTreeMap<String, String>,
    },
    /// Media has to be uploaded and referenced by id, never sent inline.
    MediaByReference,
    /// The vendor requires the system prompt as a message of the conversation,
    /// not as a top-level field.
    SystemPromptInMessages,
    /// The vendor does not accept a `seed`.
    NoSeed,
    /// The vendor does not accept stop sequences.
    NoStopSequences,
    /// A category-scoring response may omit the aggregate flagged verdict.
    ModerationCategoryVerdictsOnly,
    /// Indexed ranking uses `top_n` and `results` rather than `top_k` and `data`.
    RankingResultsEnvelope,
    /// Indexed ranking reports native token and billed-unit counters in the `meta` object.
    RankingMeteredMetadata,
    /// A quirk the host defines for its own transport or proxy.
    ///
    /// Adapters do not interpret it: it carries a name and whatever fields the
    /// host needs, and it exists so a host can describe its own deviation
    /// without inventing a parallel configuration. It has no effect on any
    /// wire of this crate.
    Host {
        /// The host's name for the quirk.
        name: String,
        /// What the host needs to describe it, kept verbatim.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        fields: BTreeMap<String, String>,
    },
}
