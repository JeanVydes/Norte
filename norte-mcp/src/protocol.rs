//! The MCP wire types, modelled faithfully but not exhaustively.
//!
//! The structs here are the exact shapes that cross the transport. Optional
//! fields are skipped when absent, and unknown fields are preserved in an
//! `extra` map so a newer server cannot be silently lossy. The mapping onto the
//! neutral core domain lives in [`crate::tool`] and [`crate::server`]; this
//! module stays a pure description of the protocol.
//!
//! The types are grouped by the domain they belong to: the handshake, the
//! three capability families (tools, resources, prompts), the payloads they
//! share, and the shared cursor parameter. Each type is re-exported here so
//! `protocol::` stays the single path callers use.

mod content;
mod initialize;
mod pagination;
mod prompts;
mod resources;
mod tools;

pub use content::{ContentBlock, ContentKind, ResourceContents};
pub use initialize::{
    ClientCapabilities, Implementation, InitializeParams, InitializeResult, PROTOCOL_VERSION,
    PromptsCapability, ResourcesCapability, RootsCapability, ServerCapabilities, ToolsCapability,
};
pub use pagination::PaginatedParams;
pub use prompts::{
    GetPromptParams, GetPromptResult, ListPromptsResult, Prompt, PromptArgument, PromptMessage,
    PromptRole,
};
pub use resources::{
    ListResourceTemplatesResult, ListResourcesResult, ReadResourceParams, ReadResourceResult,
    Resource, ResourceTemplate,
};
pub use tools::{CallToolParams, CallToolResult, ListToolsResult, ToolDefinition};

#[cfg(test)]
mod tests;
