//! Wrapping remote tools as host tools and registering them in a registry.

use std::sync::Arc;

use norte_core::{AnyFunction, ToolRegistry};

use crate::error::McpResult;
use crate::tool::RemoteTool;

use super::McpClient;

impl McpClient {
    /// Wraps every remote tool as a namespace host tool.
    ///
    /// Each remote tool becomes one [`AnyFunction`] named
    /// `mcp__<namespace>__<tool>`, so per-tool schemas, approvals and audit
    /// records survive intact.
    ///
    /// # Errors
    ///
    /// Returns a transport or RPC error when the tool list cannot be fetched, and
    /// a protocol error when a remote tool name cannot be mapped.
    pub async fn tools(self: &Arc<Self>, namespace: &str) -> McpResult<Vec<Arc<dyn AnyFunction>>> {
        let definitions = self.list_tools().await?;
        let mut tools: Vec<Arc<dyn AnyFunction>> = Vec::with_capacity(definitions.len());
        for definition in definitions {
            let tool = RemoteTool::new(Arc::clone(self), namespace, definition)?;
            tools.push(Arc::new(tool));
        }
        Ok(tools)
    }

    /// Fetches the remote tools and registers them in a host registry.
    ///
    /// # Errors
    ///
    /// Returns a transport or RPC error when the tool list cannot be fetched, and
    /// a core error when a namespaced name collides with an existing tool.
    pub async fn register_into(
        self: &Arc<Self>,
        registry: &mut ToolRegistry,
        namespace: &str,
    ) -> McpResult<usize> {
        let tools = self.tools(namespace).await?;
        let count = tools.len();
        for tool in tools {
            registry.register(tool)?;
        }
        Ok(count)
    }
}
