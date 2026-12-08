//! The tool itself: what a host configures, and the executor the registry calls.

use super::{FnExecutor, Result, ShellRequest, ShellTool, ToolContext, ToolOutput};

impl Default for ShellTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl FnExecutor<ShellRequest, ToolOutput> for ShellTool {
    async fn call(&self, request: ShellRequest) -> Result<ToolOutput> {
        self.run(&ToolContext::new(), &request).await
    }

    async fn call_with_context(
        &self,
        context: &ToolContext,
        request: ShellRequest,
    ) -> Result<ToolOutput> {
        self.run(context, &request).await
    }
}
