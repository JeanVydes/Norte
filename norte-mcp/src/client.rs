//! The outbound MCP client.
//!
//! A client owns one transport and one background read loop. Calls are sent
//! directly on the transport and the response is routed back by request id, so
//! many calls may be in flight at once without serializing on the reader.

use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::AtomicI64;
use std::time::Duration;

use crate::error::{McpError, McpResult};

use crate::protocol::{
    ClientCapabilities, Implementation, InitializeParams, InitializeResult, PROTOCOL_VERSION,
};
use crate::transport::{MessageSender, Transport};

mod pagination;
mod pending;

pub use pending::{Connection, Terminal};

mod reader;
mod rpc;
mod tools;

/// How a client introduces itself and how patient it is.
#[derive(Clone, Debug, Default)]
pub struct ClientOptions {
    /// The implementation descriptor sent during `initialize`.
    pub client_info: Implementation,
    /// The capabilities advertised during `initialize`.
    pub capabilities: ClientCapabilities,
    /// An optional deadline for a single request. `None` waits indefinitely.
    pub request_timeout: Option<Duration>,
    /// How many pages one listing follows before it gives up.
    ///
    /// A server that keeps answering with a fresh cursor would otherwise be
    /// walked forever, and its items accumulated without end.
    pub max_pages: usize,
}

/// The pages one listing follows when the client names no bound.
pub const DEFAULT_MAX_PAGES: usize = 100;

impl ClientOptions {
    /// Sets the per-request deadline.
    #[must_use]
    pub fn with_request_timeout(mut self, timeout: Duration) -> Self {
        self.request_timeout = Some(timeout);
        self
    }

    /// Sets how many pages a listing may follow.
    #[must_use]
    pub fn with_max_pages(mut self, pages: usize) -> Self {
        self.max_pages = pages;
        self
    }
}

/// A connected MCP client.
pub struct McpClient {
    transport: Arc<dyn MessageSender>,
    lifecycle: Connection,
    next_id: AtomicI64,
    init: OnceLock<InitializeResult>,
    client_info: Implementation,
    capabilities: ClientCapabilities,
    request_timeout: Option<Duration>,
    max_pages: usize,
    reader: tokio::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl McpClient {
    /// Connects to a peer and completes the `initialize` handshake.
    ///
    /// # Errors
    ///
    /// Returns a transport error when the handshake cannot be delivered, and an
    /// RPC or protocol error when the peer rejects or malforms it.
    pub async fn connect(transport: impl Transport, options: ClientOptions) -> McpResult<Self> {
        let lifecycle = transport.connection();
        let sender = transport.sender();
        let reader = tokio::spawn(reader::run(
            transport,
            Arc::clone(&sender),
            lifecycle.clone(),
        ));
        let client = Self {
            transport: sender,
            lifecycle,
            next_id: AtomicI64::new(1),
            init: OnceLock::new(),
            client_info: options.client_info,
            capabilities: options.capabilities,
            request_timeout: options.request_timeout,
            max_pages: match options.max_pages {
                0 => DEFAULT_MAX_PAGES,
                pages => pages,
            },
            reader: tokio::sync::Mutex::new(Some(reader)),
        };
        if let Err(error) = client.handshake().await {
            let _ = client.shutdown().await;
            return Err(error);
        }
        Ok(client)
    }

    /// Spawns `program` and connects over its stdio streams.
    ///
    /// # Errors
    ///
    /// Returns a transport error when the process cannot be spawned and whatever
    /// [`McpClient::connect`] would return.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn connect_stdio(
        program: impl AsRef<std::ffi::OsStr>,
        args: &[String],
        options: ClientOptions,
    ) -> McpResult<Self> {
        let transport = crate::transport::StdioTransport::spawn(program, args)?;
        Self::connect(transport, options).await
    }

    /// Cancels owned work, joins the reader and completes transport cleanup.
    ///
    /// # Errors
    /// Returns a transport cleanup error.
    pub async fn shutdown(&self) -> McpResult<()> {
        self.lifecycle.finish(Terminal::Closed);
        let mut slot = self.reader.lock().await;
        if let Some(reader) = slot.take() {
            reader.abort();
            let _ = reader.await;
        }
        self.transport.shutdown().await
    }

    async fn handshake(&self) -> McpResult<()> {
        let params = InitializeParams {
            protocol_version: PROTOCOL_VERSION.to_owned(),
            capabilities: self.capabilities.clone(),
            client_info: self.client_info.clone(),
        };
        let value = self
            .request("initialize", Some(serde_json::to_value(params)?))
            .await?;
        let result: InitializeResult = serde_json::from_value(value)?;
        if result.protocol_version != PROTOCOL_VERSION {
            return Err(McpError::Unsupported(format!(
                "MCP version {}",
                result.protocol_version
            )));
        }
        self.init
            .set(result)
            .map_err(|_| McpError::Protocol("initialize ran twice".to_owned()))?;
        self.notify("notifications/initialized", None).await
    }
}

impl std::fmt::Debug for McpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpClient")
            .field("server_info", &self.server_info())
            .field("protocol_version", &self.protocol_version())
            .finish_non_exhaustive()
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        self.lifecycle.finish(Terminal::Closed);
        if let Some(reader) = self.reader.get_mut().as_ref() {
            reader.abort();
        }
    }
}
