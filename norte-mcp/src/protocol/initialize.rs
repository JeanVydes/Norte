//! Implementation descriptors, capabilities and the `initialize` exchange that negotiates them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The protocol revision this crate speaks. Servers may negotiate a different
/// one; whatever they answer with is stored on the session.
pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// Identifies a client or server implementation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Implementation {
    /// The implementation name.
    pub name: String,
    /// The implementation version.
    pub version: String,
    /// An optional human-facing display title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Any additional fields the peer sent.
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}

impl Implementation {
    /// Builds an implementation descriptor without a title.
    #[must_use]
    pub fn new(name: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            version: version.into(),
            title: None,
            extra: BTreeMap::new(),
        }
    }
}

impl Default for Implementation {
    fn default() -> Self {
        Self::new("norte-mcp", env!("CARGO_PKG_VERSION"))
    }
}

/// A client's filesystem-roots capability.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RootsCapability {
    /// Whether the client can notify the server when roots change.
    #[serde(default)]
    pub list_changed: bool,
}

/// The capabilities a client advertises during `initialize`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientCapabilities {
    /// Present when the client can expose filesystem roots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roots: Option<RootsCapability>,
    /// Present when the client can service sampling requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sampling: Option<Value>,
    /// Present when the client can service elicitation requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elicitation: Option<Value>,
    /// Any additional capabilities the client advertises.
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}

/// The tools capability of a server.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolsCapability {
    /// Whether the server notifies the client when the tool list changes.
    #[serde(default)]
    pub list_changed: bool,
}

/// The resources capability of a server.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourcesCapability {
    /// Whether the server supports resource-change subscriptions.
    #[serde(default)]
    pub subscribe: bool,
    /// Whether the server notifies the client when the resource list changes.
    #[serde(default)]
    pub list_changed: bool,
}

/// The prompts capability of a server.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptsCapability {
    /// Whether the server notifies the client when the prompt list changes.
    #[serde(default)]
    pub list_changed: bool,
}

/// The capabilities a server advertises during `initialize`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerCapabilities {
    /// Present when the server exposes tools.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<ToolsCapability>,
    /// Present when the server exposes resources.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resources: Option<ResourcesCapability>,
    /// Present when the server exposes prompts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompts: Option<PromptsCapability>,
    /// Present when the server exposes logging.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logging: Option<Value>,
    /// Present when the server exposes completions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completions: Option<Value>,
    /// Present when the server exposes experimental capabilities.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub experimental: Option<Value>,
    /// Any additional capabilities the server advertises.
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}

/// The parameters of an `initialize` request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeParams {
    /// The protocol revision the client wants to use.
    pub protocol_version: String,
    /// The client's capabilities.
    pub capabilities: ClientCapabilities,
    /// The client's implementation descriptor.
    pub client_info: Implementation,
}

/// The result of an `initialize` request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResult {
    /// The protocol revision the server settled on.
    pub protocol_version: String,
    /// The server's capabilities.
    pub capabilities: ServerCapabilities,
    /// The server's implementation descriptor.
    pub server_info: Implementation,
    /// Optional guidance for the model, e.g. how to use the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// Any additional fields the server sent.
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}
