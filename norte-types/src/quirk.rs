use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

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
#[derive(
    Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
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

/// The field a wire writes the output limit under.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum MaxTokensField {
    /// `max_tokens`, the original name.
    MaxTokens,
    /// `max_completion_tokens`, the newer one.
    MaxCompletionTokens,
    /// `max_output_tokens`, the Responses spelling.
    MaxOutputTokens,
    /// `generation_config.maxOutputTokens`, Gemini's.
    MaxOutputTokensNested,
}

/// How a wire lets the host steer thinking.
#[derive(
    Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ThinkingControl {
    /// A `thinking` object with a budget.
    Budget,
    /// A `reasoning` object, as the routers take.
    ReasoningObject,
    /// A `reasoning_split` flag that moves reasoning into its own field.
    ReasoningSplit,
    /// Thinking is controlled by the model, with no request field.
    None,
    /// A field the host names, with the value it takes when thinking is on and
    /// the value it takes when it is off.
    Field {
        /// The field name.
        name: String,
        /// The value that enables it.
        enabled: String,
        /// The value that disables it, when the wire has one: a wire that
        /// only knows the enabling value omits the field to turn thinking off.
        disabled: Option<String>,
    },
}

/// How a wire represents reasoning.
#[derive(
    Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningFormat {
    /// One string field, such as `reasoning_content`.
    Field {
        /// The field name.
        name: String,
    },
    /// A list of structured blocks in a field, such as `reasoning_details`.
    Structured {
        /// The field name.
        field: String,
    },
    /// Content blocks of a type inside the content list, such as `thinking`.
    ContentBlocks {
        /// The block type.
        block_type: String,
    },
    /// Tags inside the text, such as `<thinking>` and `</thinking>`.
    InlineTags {
        /// The opening tag.
        opening: String,
        /// The closing tag.
        closing: String,
    },
}

/// When a wire needs earlier reasoning sent back.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningReplay {
    /// Never send it back.
    Never,
    /// Only on turns that carry a tool call.
    ToolCallTurns,
    /// Only within the turn being answered.
    CurrentTurn,
    /// Every assistant turn.
    AllAssistantTurns,
    /// Every assistant turn, but only when the request has tools.
    AllAssistantTurnsWhenToolsPresent,
}

/// How a wire writes the arguments of a tool call.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ToolArgumentsFormat {
    /// A `JSON` string, which the model fills in token by token.
    JsonString,
    /// A `JSON` object, sent whole.
    JsonObject,
}

/// How a wire frames its stream.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum StreamFraming {
    /// Server-sent events.
    Sse,
    /// Newline-delimited `JSON`.
    Ndjson,
    /// A sequence of `JSON` values without a delimiter.
    JsonSequence,
}

/// How a wire says its stream ended.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum StreamTermination {
    /// A sentinel such as `[DONE]`.
    SentinelRequired,
    /// A finish event.
    FinishEventRequired,
    /// Either of the two.
    FinishEventOrSentinel,
    /// End of input, which only a protocol that defines it may use.
    Eof,
}

/// How a wire reports usage in a stream.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum StreamUsageMode {
    /// Each usage event is the whole count so far.
    Snapshot,
    /// Each usage event adds to the previous one.
    Incremental,
    /// Usage arrives once, at the end.
    FinalOnly,
}

impl Quirk {
    /// A quirk the host defines, with no fields.
    #[must_use]
    pub fn host(name: impl Into<String>) -> Self {
        Self::Host {
            name: name.into(),
            fields: BTreeMap::new(),
        }
    }

    /// Whether this is a host's own quirk, which no adapter interprets.
    #[must_use]
    pub fn is_host(&self) -> bool {
        matches!(self, Self::Host { .. })
    }
}

/// An ordered set of [`Quirk`]s with the standard [`BTreeSet`] API.
///
/// Iteration borrows the quirks in deterministic enum order. Serialization is
/// an array of snake-case names, such as `["no_stream_usage", "no_prompt_cache_key"]`,
/// and a quirk that carries data is an object, such as
/// `{"max_tokens_field": "max_completion_tokens"}`.
pub type Quirks = BTreeSet<Quirk>;
