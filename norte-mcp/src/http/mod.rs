//! The Streamable HTTP transport of MCP, as a protocol adapter over the
//! shared HTTP port.
//!
//! MCP over HTTP is not a duplex pipe, so this does not pretend to be one. Every
//! message the client sends is one POST, and the server answers that POST either
//! with a single JSON object or with an SSE stream that carries the answer and
//! whatever the server wants to say in the meantime. A GET opens a second stream
//! for the messages the server starts by itself.
//!
//! The HTTP itself is `norte_http`'s: this adapter owns the MCP semantics on top
//! of it, the session, the JSON-RPC and the meaning of the statuses, and leaves
//! the transport, its profiles and its three runtimes to the port. That is why
//! the same adapter works on a native process, a browser and a WASI host.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use norte_http::Headers;
use norte_http::HttpTransport as HttpPort;
use norte_http::port::{Body, HttpMethod, HttpRequest, HttpResponse};
use tokio::sync::{Mutex, mpsc};

mod limits;
mod post;
mod sse;
mod stream;

use self::limits::{ACCEPT_BOTH, SESSION_HEADER};

use crate::error::{McpError, McpResult};
use crate::jsonrpc::Message;
use crate::transport::Transport;

/// A client speaking MCP to one endpoint over Streamable HTTP.
pub struct HttpTransport {
    transport: Arc<dyn HttpPort>,
    endpoint: String,
    /// The headers every request carries, so a token is set once.
    headers: Headers,
    /// The session the server handed out, once it has.
    session: Mutex<Option<String>>,
    /// Set when the server ended the session: no request is carried on it
    /// afterwards, whichever task saw the `404` first.
    expired: AtomicBool,
    /// Messages waiting to be handed to `recv`, in the order they arrived.
    ///
    /// The receiver is handed out once, to the one caller that reads: the
    /// transport contract allows a single reader, and a shared lock would only
    /// serialize several readers instead of forbidding them.
    incoming: Mutex<Option<mpsc::Receiver<Message>>>,
    /// The one receiver, once a caller has taken it.
    reader: Mutex<Option<mpsc::Receiver<Message>>>,
    /// The writing end of [`HttpTransport::incoming`], cloned into the tasks.
    sender: mpsc::Sender<Message>,
    /// The last event id of the POST stream, for a resume of that stream.
    post_event: Mutex<Option<String>>,
    /// The last event id of the background GET stream. It is kept apart from
    /// the POST one: they are independent streams, and resuming one from the
    /// other's cursor would skip or replay the wrong events.
    get_event: Mutex<Option<String>>,
    /// Whether the background GET stream is running.
    streaming: AtomicBool,
    /// The background GET task, so it can be cancelled rather than left to
    /// notice a flag between reconnects.
    stream_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// How long one request may take.
    request_timeout: Duration,
}

impl HttpTransport {
    /// A transport that will speak to `endpoint` through `transport`.
    ///
    /// Nothing is sent until the client does its handshake.
    ///
    /// # Errors
    ///
    /// Returns a transport error when the endpoint is not a valid absolute URL.
    pub fn new(endpoint: impl Into<String>, transport: Arc<dyn HttpPort>) -> McpResult<Self> {
        let endpoint = endpoint.into();
        // Validated once, so every request can address it without re-parsing.
        if url::Url::parse(&endpoint).is_err() {
            return Err(McpError::Transport(format!(
                "the endpoint is not an absolute URL: {endpoint}"
            )));
        }
        let (sender, receiver) = mpsc::channel(64);
        Ok(Self {
            transport,
            endpoint,
            headers: Headers::new(),
            session: Mutex::new(None),
            expired: AtomicBool::new(false),
            incoming: Mutex::new(Some(receiver)),
            reader: Mutex::new(None),
            sender,
            post_event: Mutex::new(None),
            get_event: Mutex::new(None),
            streaming: AtomicBool::new(false),
            stream_task: Mutex::new(None),
            request_timeout: Duration::from_secs(60),
        })
    }

    /// Adds a header every request carries, such as an authorization token.
    ///
    /// # Errors
    ///
    /// Returns a transport error when the name or the value is not a legal HTTP
    /// header, which is what a token with a stray newline would be.
    pub fn with_header(mut self, name: &str, value: &str) -> McpResult<Self> {
        self.headers
            .append(name, value)
            .map_err(|error| McpError::Transport(format!("bad header: {error}")))?;
        Ok(self)
    }

    /// Starts the stream the server uses for messages it begins itself.
    ///
    /// Call it once the handshake has named the session. A server that offers no
    /// stream answers 405 and nothing is kept open.
    pub fn start_stream(self: &Arc<Self>) {
        if self.request_timeout.is_zero() {
            return;
        }
        let this = Arc::clone(self);
        tokio::spawn(async move {
            this.open_stream().await;
        });
    }

    /// Sets the deadline for one request.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.request_timeout = timeout;
        self
    }

    /// The request to `url` carrying the configured headers.
    fn request(&self, url: &str) -> McpResult<HttpRequest> {
        let parsed = url::Url::parse(url)
            .map_err(|error| McpError::Transport(format!("bad URL: {error}")))?;
        let mut request = HttpRequest::to(parsed, HttpMethod::Post);
        for (name, values) in self.headers.iter() {
            for value in values {
                request.headers.append(name.as_str(), value.clone())?;
            }
        }
        Ok(request)
    }

    /// Sends one message and pushes whatever the server answers.
    async fn post(&self, message: Message) -> McpResult<()> {
        // A session the server already ended carries nothing: the request is
        // refused here instead of being answered with another 404.
        if self.expired.load(Ordering::SeqCst) {
            return Err(McpError::SessionExpired);
        }
        let mut request = self.request(&self.endpoint)?;
        // `accept` is a field of the request, not one of its headers: it is the
        // one the transport reads, and a second copy in `headers` would be
        // discarded.
        ACCEPT_BOTH.clone_into(&mut request.accept);
        request
            .headers
            .append("content-type", "application/json")
            .map_err(|error| McpError::Transport(error.to_string()))?;
        // The deadline is the adapter's, expressed through the port: the
        // transport honours it for the whole exchange.
        request.timeout = Some(self.request_timeout);
        request.body = Body::Bytes {
            content_type: "application/json".to_owned(),
            bytes: bytes::Bytes::from(serde_json::to_string(&message)?),
        };
        if let Some(session) = self.session.lock().await.clone() {
            request
                .headers
                .append(SESSION_HEADER, session)
                .map_err(|error| McpError::Transport(error.to_string()))?;
        }

        let response = self.transport.send(request).await?;
        // One POST's stream is read at a time: two concurrent POSTs each carry
        // their own events, and one shared cursor would resume a stream from an
        // event of the other. The lock is held for the read, not the send.
        let _cursor = self.post_event.lock().await;
        self.handle(response).await
    }

    /// Forgets the session because the server ended it, and stops the stream
    /// that belongs to it.
    ///
    /// Both the POST path and the background GET call it: a `404` on either is
    /// the same fact, and a concurrent request must not be carried on a session
    /// that is gone just because it did not see the answer itself.
    async fn expire_session(&self) {
        self.expired.store(true, Ordering::SeqCst);
        *self.session.lock().await = None;
        self.stop_stream().await;
    }

    /// Stops the background GET stream, if there is one.
    async fn stop_stream(&self) {
        self.streaming.store(false, Ordering::SeqCst);
        // The stream is cancelled, not asked to notice a flag: a GET held open
        // by the server would never give its loop another turn.
        let task = self.stream_task.lock().await.take();
        if let Some(task) = task {
            task.abort();
        }
    }

    /// Pushes one message to the reader, or reports the channel closed.
    async fn deliver(&self, message: Message) {
        let _ = self.sender.send(message).await;
    }
}

#[async_trait]
impl Transport for HttpTransport {
    async fn send(&self, message: Message) -> McpResult<()> {
        self.post(message).await
    }

    async fn recv(&self) -> McpResult<Option<Message>> {
        // The receiver is taken once and kept: one reader owns the queue, and
        // the wait is not inside a lock two readers could queue on.
        let mut reader = self.reader.lock().await;
        if reader.is_none() {
            *reader = self.incoming.lock().await.take();
        }
        let Some(receiver) = reader.as_mut() else {
            return Ok(None);
        };
        Ok(receiver.recv().await)
    }

    async fn close(&self) -> McpResult<()> {
        self.stop_stream().await;
        // A session the client no longer needs is ended explicitly, which the
        // specification prefers over leaving it to time out.
        if let Some(session) = self.session.lock().await.clone() {
            let mut request = self.request(&self.endpoint)?;
            request.method = HttpMethod::Delete;
            request.headers.append(SESSION_HEADER, session)?;
            // The answer of a delete is not read: the session is gone whether
            // the server says so or not, and a failure here must not hide that
            // the local resources are released.
            let _ = self.transport.send(request).await;
        }
        Ok(())
    }
}
