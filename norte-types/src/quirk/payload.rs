//! The data each quirk carries: how a wire spells one thing it has to express
//! its own way.
//!
//! Every enum here is a closed set, so a wire reads the variant it knows and a
//! new spelling is a compile error at every match, not a string comparison.

use serde::{Deserialize, Serialize};

/// The field a wire writes the output limit under.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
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
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ThinkingControl {
    /// A `thinking` object whose budget is the request's. A request that turns
    /// thinking off writes a zero budget, and one that names an effort writes
    /// the object without a budget, because an effort is not a budget.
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
        enabled: FieldValue,
        /// The value that disables it, when the wire has one: a wire that
        /// only knows the enabling value omits the field to turn thinking off.
        disabled: Option<FieldValue>,
        /// Whether this field is the only thinking control the wire reads, so
        /// the neutral `reasoning_effort` must not be sent beside it.
        replaces_effort: bool,
    },
}

/// One value of a named thinking field: what the wire accepts, typed.
///
/// The wire writes it as the JSON it is; this crate only names the shapes, so
/// it does not depend on a serializer.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", untagged)]
pub enum FieldValue {
    /// A string, the usual form of a vendor flag.
    Text(String),
    /// A boolean, which some vendors take instead of a string.
    Flag(bool),
    /// A number, for a level or a budget the wire names itself.
    Count(u32),
}

/// How a wire represents reasoning.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ToolArgumentsFormat {
    /// A `JSON` string, which the model fills in token by token.
    JsonString,
    /// A `JSON` object, sent whole.
    JsonObject,
}

/// How a wire frames its stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum StreamUsageMode {
    /// Each usage event is the whole count so far.
    Snapshot,
    /// Each usage event adds to the previous one.
    Incremental,
    /// Usage arrives once, at the end.
    FinalOnly,
}
