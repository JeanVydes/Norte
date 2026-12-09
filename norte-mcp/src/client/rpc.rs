//! The request/response and notification methods of [`McpClient`].

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

use serde_json::Value;
use tokio::sync::oneshot;

use crate::error::{McpError, McpResult};
use crate::jsonrpc::{Message, Notification, Request, RequestId};
use crate::protocol::{
    CallToolParams, CallToolResult, GetPromptParams, GetPromptResult, Implementation,
    ListPromptsResult, ListResourceTemplatesResult, ListResourcesResult, ListToolsResult,
    PaginatedParams, Prompt, ReadResourceParams, ReadResourceResult, Resource, ResourceContents,
    ResourceTemplate, ServerCapabilities, ToolDefinition,
};

use super::McpClient;

impl McpClient {
    /// Sends a request and waits for its response.
    ///
    /// The deadline covers the whole operation, the send included: a transport
    /// whose write waits for a peer that is not reading would otherwise block
    /// past it. The registration is a guard, so a cancelled call leaves
    /// nothing behind, and a call made after the connection ended is refused
    /// instead of waiting for an answer nobody can send.
    ///
    /// # Errors
    ///
    /// Returns [`McpError::Closed`] when the connection ended, a transport
    /// error on write failure, a deadline error when the timeout elapses, and
    /// an RPC error when the peer answers with one.
    pub async fn request(&self, method: &str, params: Option<Value>) -> McpResult<Value> {
        let id = RequestId::Number(self.next_id.fetch_add(1, Ordering::Relaxed));
        let (guard, receiver) = self.lifecycle.register(id.clone())?;
        let request = Request::new(id, method, params);
        let sent = self.transport.send(Message::Request(request));
        let exchange = async {
            sent.await?;
            self.await_response(receiver).await
        };
        match self.request_timeout {
            Some(timeout) => match tokio::time::timeout(timeout, exchange).await {
                Ok(result) => result,
                Err(_) => Err(McpError::Transport(format!(
                    "request {} timed out",
                    guard.id()
                ))),
            },
            None => exchange.await,
        }
    }

    async fn await_response(
        &self,
        receiver: oneshot::Receiver<McpResult<Value>>,
    ) -> McpResult<Value> {
        // The caller's deadline already bounds the whole operation, so the wait
        // for the answer is not given a second one: it ends when the answer
        // arrives or the connection does.
        match receiver.await {
            Ok(result) => result,
            Err(_) => Err(McpError::Closed),
        }
    }

    /// Sends a one-way notification.
    ///
    /// # Errors
    ///
    /// Returns a transport error when the notification cannot be delivered.
    pub async fn notify(&self, method: &str, params: Option<Value>) -> McpResult<()> {
        self.transport
            .send(Message::Notification(Notification::new(method, params)))
            .await
    }

    /// Pings the peer, verifying the link is alive.
    ///
    /// # Errors
    ///
    /// Returns an RPC error when the peer rejects the ping.
    pub async fn ping(&self) -> McpResult<()> {
        self.request("ping", None).await.map(|_| ())
    }

    /// Lists every tool the server exposes, following pagination cursors.
    ///
    /// # Errors
    ///
    /// Returns a transport or RPC error when a page cannot be fetched or decoded.
    pub async fn list_tools(&self) -> McpResult<Vec<ToolDefinition>> {
        self.paginate("tools/list", |value| {
            let page: ListToolsResult = serde_json::from_value(value)?;
            Ok((page.tools, page.next_cursor))
        })
        .await
    }

    /// Invokes a remote tool.
    ///
    /// # Errors
    ///
    /// Returns an RPC error when the request itself fails. A tool that ran and
    /// failed comes back as a successful [`CallToolResult`] with `is_error` set.
    pub async fn call_tool(
        &self,
        name: &str,
        arguments: Option<Value>,
    ) -> McpResult<CallToolResult> {
        let params = CallToolParams {
            name: name.to_owned(),
            arguments,
        };
        let value = self
            .request("tools/call", Some(serde_json::to_value(params)?))
            .await?;
        Ok(serde_json::from_value(value)?)
    }

    /// Lists every resource the server exposes.
    ///
    /// # Errors
    ///
    /// Returns a transport or RPC error when a page cannot be fetched or decoded.
    pub async fn list_resources(&self) -> McpResult<Vec<Resource>> {
        self.paginate("resources/list", |value| {
            let page: ListResourcesResult = serde_json::from_value(value)?;
            Ok((page.resources, page.next_cursor))
        })
        .await
    }

    /// Lists every resource template the server exposes.
    ///
    /// # Errors
    ///
    /// Returns a transport or RPC error when a page cannot be fetched or decoded.
    pub async fn list_resource_templates(&self) -> McpResult<Vec<ResourceTemplate>> {
        self.paginate("resources/templates/list", |value| {
            let page: ListResourceTemplatesResult = serde_json::from_value(value)?;
            Ok((page.resource_templates, page.next_cursor))
        })
        .await
    }

    /// Reads a resource by URI.
    ///
    /// # Errors
    ///
    /// Returns a transport or RPC error when the resource cannot be read.
    pub async fn read_resource(&self, uri: &str) -> McpResult<Vec<ResourceContents>> {
        let params = serde_json::to_value(ReadResourceParams {
            uri: uri.to_owned(),
        })?;
        let value = self.request("resources/read", Some(params)).await?;
        let result: ReadResourceResult = serde_json::from_value(value)?;
        Ok(result.contents)
    }

    /// Lists every prompt the server exposes.
    ///
    /// # Errors
    ///
    /// Returns a transport or RPC error when a page cannot be fetched or decoded.
    pub async fn list_prompts(&self) -> McpResult<Vec<Prompt>> {
        self.paginate("prompts/list", |value| {
            let page: ListPromptsResult = serde_json::from_value(value)?;
            Ok((page.prompts, page.next_cursor))
        })
        .await
    }

    /// Expands a prompt with its arguments.
    ///
    /// # Errors
    ///
    /// Returns a transport or RPC error when the prompt cannot be fetched.
    pub async fn get_prompt(
        &self,
        name: &str,
        arguments: Option<BTreeMap<String, String>>,
    ) -> McpResult<GetPromptResult> {
        let params = serde_json::to_value(GetPromptParams {
            name: name.to_owned(),
            arguments,
        })?;
        let value = self.request("prompts/get", Some(params)).await?;
        Ok(serde_json::from_value(value)?)
    }

    /// The server descriptor returned by `initialize`.
    #[must_use]
    pub fn server_info(&self) -> Option<&Implementation> {
        self.init.get().map(|init| &init.server_info)
    }

    /// The capabilities the server advertised.
    #[must_use]
    pub fn capabilities(&self) -> ServerCapabilities {
        self.init
            .get()
            .map(|init| init.capabilities.clone())
            .unwrap_or_default()
    }

    /// The protocol revision the server settled on.
    #[must_use]
    pub fn protocol_version(&self) -> Option<&str> {
        self.init.get().map(|init| init.protocol_version.as_str())
    }

    /// The optional usage guidance the server provided.
    #[must_use]
    pub fn instructions(&self) -> Option<&str> {
        self.init
            .get()
            .and_then(|init| init.instructions.as_deref())
    }

    async fn paginate<T, F>(&self, method: &str, mut extract: F) -> McpResult<Vec<T>>
    where
        F: FnMut(Value) -> McpResult<(Vec<T>, Option<String>)>,
    {
        let mut items = Vec::new();
        let mut cursor: Option<String> = None;
        // Every cursor seen, so a server that repeats one cannot make this
        // loop forever, and the page count bounds a server that mints new
        // ones without end.
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..self.max_pages {
            let params = match &cursor {
                Some(cursor) => Some(serde_json::to_value(PaginatedParams {
                    cursor: Some(cursor.clone()),
                })?),
                None => None,
            };
            let value = self.request(method, params).await?;
            let (mut page, next) = extract(value)?;
            items.append(&mut page);
            match next {
                Some(next) => {
                    if !seen.insert(next.clone()) {
                        return Err(McpError::Protocol(format!(
                            "{method} repeated the cursor `{next}`"
                        )));
                    }
                    cursor = Some(next);
                }
                None => return Ok(items),
            }
        }
        Err(McpError::Protocol(format!(
            "{method} did not end after {} pages",
            self.max_pages
        )))
    }
}
