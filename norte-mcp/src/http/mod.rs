//! MCP Streamable HTTP over the raw HTTP port. Each POST owns its response
//! stream. The optional GET is driven by the sole receiver, never a detached task.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures_util::future::{BoxFuture, FutureExt as _};
use norte_core::sync::lock_or_recover;
use norte_http::port::{Body, HttpMethod, HttpRequest, HttpResponse};
use norte_http::{Headers, HttpTransport as HttpPort};
use tokio::sync::{Semaphore, watch};
use url::Url;

use crate::protocol::PROTOCOL_VERSION;
use crate::transport::{Connection, MessageSender, Queue, QueueReader, Terminal, Transport};
use crate::{McpError, McpResult, Message};

mod limits;
mod post;
mod sse;
mod stream;
use limits::{ACCEPT_BOTH, SESSION_HEADER};

/// Configures and owns one Streamable HTTP connection.
pub struct HttpTransport {
    wire: Arc<Wire>,
    incoming: QueueReader,
    get: Option<BoxFuture<'static, ()>>,
}

struct Wire {
    port: Arc<dyn HttpPort>,
    endpoint: Url,
    headers: Headers,
    session: Mutex<Option<String>>,
    ready: watch::Sender<bool>,
    connection: Connection,
    incoming: Queue,
    posts: Semaphore,
    timeout: Mutex<Duration>,
}

impl HttpTransport {
    /// Builds a connection without sending a request.
    ///
    /// # Errors
    /// Returns an error unless the endpoint is an HTTP(S) URL without userinfo.
    pub fn new(endpoint: impl AsRef<str>, port: Arc<dyn HttpPort>) -> McpResult<Self> {
        let endpoint = Url::parse(endpoint.as_ref())
            .map_err(|_| McpError::Transport("invalid MCP endpoint".into()))?;
        if !matches!(endpoint.scheme(), "https" | "http")
            || !endpoint.username().is_empty()
            || endpoint.password().is_some()
        {
            return Err(McpError::Transport("invalid MCP HTTP endpoint".into()));
        }
        let (queue, incoming) = Queue::new(64);
        Ok(Self {
            wire: Arc::new(Wire {
                port,
                endpoint,
                headers: Headers::new(),
                session: Mutex::new(None),
                ready: watch::channel(false).0,
                connection: Connection::default(),
                incoming: queue,
                posts: Semaphore::new(16),
                timeout: Mutex::new(Duration::from_secs(60)),
            }),
            incoming,
            get: None,
        })
    }

    /// Adds an application header before connection or stream startup.
    ///
    /// # Errors
    /// Rejects invalid and protocol-owned headers, and changes after sharing the sender.
    pub fn with_header(mut self, name: &str, value: &str) -> McpResult<Self> {
        if [
            "accept",
            "content-type",
            SESSION_HEADER,
            "mcp-protocol-version",
            "last-event-id",
        ]
        .iter()
        .any(|h| name.eq_ignore_ascii_case(h))
        {
            return Err(McpError::Protocol("the header belongs to MCP".into()));
        }
        let wire = Arc::get_mut(&mut self.wire)
            .ok_or_else(|| McpError::Protocol("connection already shared".into()))?;
        wire.headers.remove(name);
        wire.headers.append(name, value)?;
        Ok(self)
    }

    /// Sets the deadline for a whole POST or DELETE and for opening a GET.
    #[must_use]
    pub fn with_timeout(self, timeout: Duration) -> Self {
        // Configuration is applied before the receiver or its sender is shared.
        *lock_or_recover(&self.wire.timeout) = timeout;
        self
    }

    /// Enables the optional GET stream after successful protocol initialization.
    /// Stream ownership belongs to this receiver; dropping it also drops the GET.
    pub fn start_stream(&mut self) {
        if self.get.is_none() {
            self.get = Some(Arc::clone(&self.wire).stream().boxed());
        }
    }
}

impl Wire {
    fn deadline(&self) -> Duration {
        *lock_or_recover(&self.timeout)
    }
    fn request(
        &self,
        method: HttpMethod,
        session: Option<&str>,
        version: bool,
    ) -> McpResult<HttpRequest> {
        let mut req = HttpRequest::to(self.endpoint.clone(), method);
        req.headers = self.headers.clone();
        if version {
            req.headers
                .append("mcp-protocol-version", PROTOCOL_VERSION)?;
        }
        if let Some(id) = session {
            req.headers.append(SESSION_HEADER, id)?;
        }
        Ok(req)
    }

    fn expire(&self) -> McpError {
        self.connection.finish(Terminal::SessionExpired);
        lock_or_recover(&self.session).take();
        McpError::SessionExpired
    }

    async fn post(&self, msg: Message) -> McpResult<()> {
        let _slot = self.posts.try_acquire().map_err(|_| McpError::Overloaded)?;
        let init = matches!(&msg,Message::Request(r) if r.method == "initialize");
        if init && *self.ready.borrow() {
            return Err(McpError::Protocol(
                "use a new connection to initialize again".into(),
            ));
        }
        let initialized =
            matches!(&msg,Message::Notification(n) if n.method == "notifications/initialized");
        let id = if let Message::Request(r) = &msg {
            Some(r.id.clone())
        } else {
            None
        };
        let session = lock_or_recover(&self.session).clone();
        let mut req = self.request(HttpMethod::Post, session.as_deref(), !init)?;
        ACCEPT_BOTH.clone_into(&mut req.accept);
        req.timeout = Some(self.deadline());
        req.body = Body::Bytes {
            content_type: "application/json".into(),
            bytes: crate::transport::encode(&msg, crate::transport::BUDGET)?.into(),
        };
        let res = self.port.send(req).await?;
        let status = res.head.status;
        if status == 404 && session.is_some() {
            return Err(self.expire());
        }
        if !(200..300).contains(&status) {
            return Err(McpError::Transport(format!(
                "MCP POST returned HTTP {status}"
            )));
        }
        if let Some(id) = id {
            self.answer(res, &id, init).await?;
        } else if status != 202 {
            return Err(McpError::Protocol(
                "a notification or response requires HTTP 202".into(),
            ));
        }
        if initialized {
            self.ready.send_replace(true);
        }
        Ok(())
    }
}

#[async_trait]
impl MessageSender for Wire {
    async fn send(&self, message: Message) -> McpResult<()> {
        self.connection
            .while_open(async {
                tokio::time::timeout(self.deadline(), self.post(message))
                    .await
                    .map_err(|_| McpError::Transport("MCP POST timed out".into()))?
            })
            .await
    }

    async fn shutdown(&self) -> McpResult<()> {
        self.connection.finish(Terminal::Closed);
        let session = lock_or_recover(&self.session).take();
        if let Some(session) = session {
            let mut req = self.request(HttpMethod::Delete, Some(&session), true)?;
            req.timeout = Some(self.deadline());
            let res = tokio::time::timeout(self.deadline(), self.port.send(req))
                .await
                .map_err(|_| McpError::Transport("MCP DELETE timed out".into()))??;
            if !matches!(res.head.status, 200..=299 | 404 | 405) {
                return Err(McpError::Transport(format!(
                    "MCP DELETE returned HTTP {}",
                    res.head.status
                )));
            }
        }
        Ok(())
    }
}

#[async_trait]
impl Transport for HttpTransport {
    fn sender(&self) -> Arc<dyn MessageSender> {
        self.wire.clone()
    }
    fn connection(&self) -> Connection {
        self.wire.connection.clone()
    }
    async fn recv(&mut self) -> McpResult<Option<Message>> {
        loop {
            let Some(get) = self.get.as_mut() else {
                return self.wire.connection.while_open(self.incoming.recv()).await;
            };
            tokio::select! {
                result = self.wire.connection.while_open(self.incoming.recv()) => return result,
                () = get => self.get = None,
            }
        }
    }
}

impl Drop for HttpTransport {
    fn drop(&mut self) {
        self.wire.connection.finish(Terminal::Closed);
    }
}

#[cfg(test)]
#[path = "../../tests/unit/http_tests.rs"]
mod tests;
