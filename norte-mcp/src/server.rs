//! The inbound MCP server.
//!
//! An [`McpServer`] wraps a host [`ToolRegistry`] and answers the tool methods of
//! the protocol. Registration stays where it belongs — the registry built when
//! the agent is constructed — so this type is a thin, stateless adapter that lets
//! the very same tools a local model sees be published to any MCP client.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde_json::Value;

use norte_core::{CallId, Error as CoreError, ToolContext, ToolName, ToolRegistry, ToolSpec};

use crate::convert::output_to_result;
use crate::error::McpResult;
use crate::jsonrpc::codes::INVALID_PARAMS;
use crate::jsonrpc::{Message, Request, Response, RpcError};
use crate::protocol::{
    CallToolParams, CallToolResult, Implementation, InitializeParams, InitializeResult,
    ListPromptsResult, ListResourceTemplatesResult, ListResourcesResult, ListToolsResult,
    PROTOCOL_VERSION, PaginatedParams, ServerCapabilities, ToolDefinition, ToolsCapability,
};
use crate::transport::Transport;

/// The default number of tools returned in one `tools/list` page.
const DEFAULT_PAGE_SIZE: usize = 100;

/// Serves a [`ToolRegistry`] over any [`Transport`].
pub struct McpServer {
    registry: Arc<ToolRegistry>,
    server_info: Implementation,
    instructions: Option<String>,
    page_size: usize,
}

impl McpServer {
    /// Wraps a registry for serving.
    #[must_use]
    pub fn new(registry: Arc<ToolRegistry>) -> Self {
        Self {
            registry,
            server_info: Implementation::default(),
            instructions: None,
            page_size: DEFAULT_PAGE_SIZE,
        }
    }

    /// Overrides the implementation descriptor reported to clients.
    #[must_use]
    pub fn with_server_info(mut self, server_info: Implementation) -> Self {
        self.server_info = server_info;
        self
    }

    /// Sets optional usage guidance reported to clients.
    #[must_use]
    pub fn with_instructions(mut self, instructions: impl Into<String>) -> Self {
        self.instructions = Some(instructions.into());
        self
    }

    /// Sets the maximum tools per `tools/list` page.
    #[must_use]
    pub fn with_page_size(mut self, page_size: usize) -> Self {
        self.page_size = page_size.max(1);
        self
    }

    /// Serves requests until the transport ends.
    ///
    /// # Errors
    ///
    /// Returns a transport error when reading or writing fails, and the registry's
    /// error only when a response cannot be encoded.
    pub async fn serve(&self, mut transport: impl Transport) -> McpResult<()> {
        loop {
            let Some(message) = transport.recv().await? else {
                break;
            };
            match message {
                Message::Request(request) => {
                    let response = self.dispatch(&request).await;
                    transport.sender().send(Message::Response(response)).await?;
                }
                Message::Notification(notification) => {
                    tracing::debug!(method = %notification.method, "mcp client notification");
                }
                Message::Response(response) => {
                    tracing::debug!(id = %response.id, "unexpected mcp response on the server side");
                }
            }
        }
        Ok(())
    }

    async fn dispatch(&self, request: &Request) -> Response {
        let id = request.id.clone();
        match self.handle(&request.method, request.params.clone()).await {
            Ok(result) => Response::success(id, result),
            Err(error) => Response::error(id, RpcError::from(error)),
        }
    }

    async fn handle(&self, method: &str, params: Option<Value>) -> McpResult<Value> {
        match method {
            "initialize" => self.initialize(params),
            "ping" => Ok(Value::Object(serde_json::Map::new())),
            "tools/list" => self.tools_list(params),
            "tools/call" => self.tools_call(params).await,
            "resources/list" => Ok(serde_json::to_value(ListResourcesResult {
                resources: Vec::new(),
                next_cursor: None,
            })?),
            "resources/templates/list" => Ok(serde_json::to_value(ListResourceTemplatesResult {
                resource_templates: Vec::new(),
                next_cursor: None,
            })?),
            "prompts/list" => Ok(serde_json::to_value(ListPromptsResult {
                prompts: Vec::new(),
                next_cursor: None,
            })?),
            other => Err(crate::error::McpError::Unsupported(format!(
                "method not found: {other}"
            ))),
        }
    }

    fn capabilities(&self) -> ServerCapabilities {
        ServerCapabilities {
            tools: (!self.registry.is_empty()).then(ToolsCapability::default),
            ..ServerCapabilities::default()
        }
    }

    fn initialize(&self, params: Option<Value>) -> McpResult<Value> {
        let _: InitializeParams = decode_params(params)?;
        let result = InitializeResult {
            protocol_version: PROTOCOL_VERSION.to_owned(),
            capabilities: self.capabilities(),
            server_info: self.server_info.clone(),
            instructions: self.instructions.clone(),
            extra: BTreeMap::new(),
        };
        Ok(serde_json::to_value(result)?)
    }

    fn tools_list(&self, params: Option<Value>) -> McpResult<Value> {
        let PaginatedParams { cursor } = match params {
            Some(value) => serde_json::from_value(value)
                .map_err(|error| crate::error::McpError::rpc(INVALID_PARAMS, error.to_string()))?,
            None => PaginatedParams::default(),
        };
        let specs = self.registry.specs();
        let start = match cursor.as_deref() {
            Some(cursor) => specs
                .iter()
                .position(|spec| spec.name.as_str() == cursor)
                .map_or(0, |index| index.saturating_add(1)),
            None => 0,
        };
        let end = start.saturating_add(self.page_size).min(specs.len());
        let page = specs.get(start..end).unwrap_or_default();
        let tools = page.iter().map(spec_to_definition).collect();
        let next_cursor = if end < specs.len() && end > start {
            end.checked_sub(1)
                .and_then(|last| specs.get(last))
                .map(|spec| spec.name.as_str().to_owned())
        } else {
            None
        };
        Ok(serde_json::to_value(ListToolsResult {
            tools,
            next_cursor,
        })?)
    }

    async fn tools_call(&self, params: Option<Value>) -> McpResult<Value> {
        let params: CallToolParams = decode_params(params)?;
        let name = ToolName::new(params.name.clone())
            .map_err(|error| crate::error::McpError::rpc(INVALID_PARAMS, error.to_string()))?;
        let arguments = params
            .arguments
            .unwrap_or_else(|| Value::Object(serde_json::Map::new()));
        let context = ToolContext::new().with_call(CallId::new());
        match self.registry.execute(&context, &name, arguments).await {
            Ok(output) => Ok(serde_json::to_value(output_to_result(output))?),
            Err(error @ (CoreError::ToolNotFound(_) | CoreError::InvalidToolArguments { .. })) => {
                Err(crate::error::McpError::rpc(
                    INVALID_PARAMS,
                    error.to_string(),
                ))
            }
            Err(error) => Ok(serde_json::to_value(CallToolResult::error(
                error.to_string(),
            ))?),
        }
    }
}

impl std::fmt::Debug for McpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpServer")
            .field("server_info", &self.server_info)
            .field("tools", &self.registry.len())
            .field("page_size", &self.page_size)
            .finish_non_exhaustive()
    }
}

fn spec_to_definition(spec: &ToolSpec) -> ToolDefinition {
    let extra = BTreeMap::new();
    ToolDefinition {
        name: spec.name.as_str().to_owned(),
        title: None,
        description: Some(spec.description.clone()),
        input_schema: spec.parameters.clone(),
        output_schema: None,
        annotations: None,
        extra,
    }
}

fn decode_params<T: DeserializeOwned>(params: Option<Value>) -> McpResult<T> {
    let value = params.unwrap_or_else(|| Value::Object(serde_json::Map::new()));
    serde_json::from_value(value)
        .map_err(|error| crate::error::McpError::rpc(INVALID_PARAMS, error.to_string()))
}

#[cfg(test)]
#[path = "../tests/unit/server_tests.rs"]
mod tests;
