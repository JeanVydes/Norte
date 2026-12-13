use std::collections::BTreeMap;
use std::pin::Pin;

use futures_core::Stream;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::capability::GenerationCapabilities;
use crate::domain::continuity::{ContinuityFragment, ContinuityToken, ReplayDecision};
use crate::domain::message::Message;
use crate::error::{Error, Result};
use crate::id::{ModelRef, ToolName, VendorExtensionKey, WireFamily};
use crate::stream::StreamEvent;

/// The boxed event stream one model call returns.
pub type ModelStream = Pin<Box<dyn Stream<Item = Result<StreamEvent>> + Send + 'static>>;

/// Request extension key carrying the originating session id, so adapters can
/// derive a stable provider cache key without inventing their own identity.
pub const SESSION_EXTENSION: VendorExtensionKey = VendorExtensionKey::Session;

/// Session-metadata key carrying the effective request options of the last turn
/// (FR-EXP-7). This is a convention for hosts that persist turn options;
/// the model port does not manage session metadata.
pub const TURN_OPTIONS_KEY: &str = "norte.turn_options";

/// Session-metadata key carrying the tool results already produced for an
/// assistant message whose remaining calls parked for approval, so resuming
/// does not run those calls a second time (FR-APPR-8). This legacy host
/// convention is not read or maintained by the model port.
pub const PARTIAL_TOOLS_KEY: &str = "norte.partial_tools";

/// The largest `top_logprobs` count the neutral model accepts. Every supported
/// wire family caps the count at 20.
pub const MAX_TOP_LOGPROBS: u8 = 20;

/// How a model may use the tools of a turn.
///
/// The neutral vocabulary the four wires share: a vendor that cannot express
/// one variant rejects it with a capability error instead of guessing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "mode", content = "tool")]
#[non_exhaustive]
pub enum ToolChoice {
    /// The model decides whether to call a tool.
    Auto,
    /// The model must not call a tool.
    None,
    /// The model must call one of the tools it was given.
    Required,
    /// The model must call this tool.
    Tool(ToolName),
}

mod extensions;
mod limits;
mod params;
mod request;
mod turn;

pub use extensions::*;
pub use limits::StreamLimits;
pub use params::GenerationParams;
pub use request::ModelRequest;
pub use turn::TurnOptions;

#[cfg(test)]
mod tests;
