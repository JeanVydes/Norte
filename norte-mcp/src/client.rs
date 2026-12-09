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
use crate::jsonrpc::codes::METHOD_NOT_FOUND;
use crate::jsonrpc::{Message, Response, RpcError};
use crate::protocol::{
    ClientCapabilities, Implementation, InitializeParams, InitializeResult, PROTOCOL_VERSION,
};
use crate::transport::Transport;

mod pending;

pub(crate) use pending::Lifecycle;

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
    transport: Arc<dyn Transport>,
    lifecycle: Lifecycle,
    next_id: AtomicI64,
    init: OnceLock<InitializeResult>,
    client_info: Implementation,
    capabilities: ClientCapabilities,
    request_timeout: Option<Duration>,
    max_pages: usize,
    reader: tokio::task::JoinHandle<()>,
}

impl McpClient {
    /// Connects to a peer and completes the `initialize` handshake.
    ///
    /// # Errors
    ///
    /// Returns a transport error when the handshake cannot be delivered, and an
    /// RPC or protocol error when the peer rejects or malforms it.
    pub async fn connect(transport: Arc<dyn Transport>, options: ClientOptions) -> McpResult<Self> {
        let lifecycle = Lifecycle::new();
        let reader = tokio::spawn(read_loop(Arc::clone(&transport), lifecycle.clone()));
        let client = Self {
            transport,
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
            reader,
        };
        if let Err(error) = client.handshake().await {
            client.reader.abort();
            let _ = client.transport.close().await;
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
        Self::connect(Arc::new(transport), options).await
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
        // The reader is stopped and the connection is marked closed: a request
        // still waiting is resolved with `Closed` instead of hanging on an
        // answer no task is left to receive.
        self.reader.abort();
        self.lifecycle.close();
        // The transport is told too, without waiting for it: a background stream
        // may hold a handle of its own, and only the transport's own close signal
        // ends it. Dropping cannot await, so the close runs on its own task.
        let transport = std::sync::Arc::clone(&self.transport);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                if let Err(error) = transport.close().await {
                    tracing::debug!(%error, "the mcp transport did not close cleanly");
                }
            });
        }
    }
}

/// How many answers to server requests one connection writes at once.
///
/// The reader spawns a task per request so a full queue cannot deadlock it, and
/// this is what keeps a server that asks faster than it can be answered from
/// growing tasks without end: past the bound, the reader waits for a slot.
const MAX_ANSWERS_IN_FLIGHT: usize = 8;

async fn read_loop(transport: Arc<dyn Transport>, lifecycle: Lifecycle) {
    // The answers in flight, and the slots that bound them. A permit is held by
    // the task that writes an answer, so it is released exactly when it ends.
    let slots = Arc::new(tokio::sync::Semaphore::new(MAX_ANSWERS_IN_FLIGHT));
    let mut answers: Vec<tokio::task::JoinHandle<()>> = Vec::new();
    loop {
        match transport.recv().await {
            Ok(Some(Message::Response(response))) => {
                let id = response.id.clone();
                lifecycle.answer(&id, response.into_result());
            }
            Ok(Some(Message::Request(request))) => {
                // The answer is written in a task of its own: a transport whose
                // write waits on the same queue this loop reads from would
                // otherwise deadlock, the loop waiting to write and nothing left
                // to read. The loop goes on reading what the server sends.
                tracing::debug!(method = %request.method, "mcp server request is not handled");
                let error = RpcError::new(
                    METHOD_NOT_FOUND,
                    format!("unsupported client method: {}", request.method),
                    None,
                );
                let answer = Message::Response(Response::error(request.id.clone(), error));
                let Ok(slot) = Arc::clone(&slots).acquire_owned().await else {
                    break;
                };
                let transport = Arc::clone(&transport);
                answers.retain(|task| !task.is_finished());
                answers.push(tokio::spawn(async move {
                    let _slot = slot;
                    if let Err(error) = transport.send(answer).await {
                        tracing::debug!(%error, "failed to answer an mcp server request");
                    }
                }));
            }
            Ok(Some(Message::Notification(notification))) => {
                tracing::debug!(method = %notification.method, "mcp server notification");
            }
            Ok(None) => break,
            Err(error) => {
                tracing::debug!(%error, "mcp read loop stopped");
                break;
            }
        }
    }
    // No request is admitted after this, and every waiting one is answered
    // with `Closed`.
    lifecycle.close();
    for answer in answers {
        answer.abort();
    }
}
