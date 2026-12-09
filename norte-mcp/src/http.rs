//! The Streamable HTTP transport.
//!
//! MCP over HTTP is not a duplex pipe, so this does not pretend to be one. Every
//! message the client sends is one POST, and the server answers that POST either
//! with a single JSON object or with an SSE stream that carries the answer and
//! whatever the server wants to say in the meantime. A GET opens a second stream
//! for the messages the server starts by itself.
//!
//! The pair of queues in the middle is what bridges the two shapes: `send`
//! performs the round trip and pushes what comes back, `recv` hands it out in
//! order. That keeps the [`Transport`] contract — one reader, one writer, both
//! concurrent — without inventing a pipe that HTTP does not have.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderValue};
use reqwest::{Client, StatusCode};
use serde_json::Value;
use tokio::sync::{Mutex, mpsc};

mod limits;
mod sse;
mod stream;

use self::limits::{
    ACCEPT_BOTH, ACCEPT_STREAM, LAST_EVENT_HEADER, SESSION_HEADER, read_bounded, request_error,
};

use crate::error::{McpError, McpResult};
use crate::jsonrpc::Message;
use crate::transport::Transport;

/// A client speaking MCP to one endpoint over Streamable HTTP.
pub struct HttpTransport {
    client: Client,
    endpoint: String,
    /// The headers every request carries, so a token is set once.
    headers: HeaderMap,
    /// The session the server handed out, once it has.
    session: Mutex<Option<String>>,
    /// Messages waiting to be handed to `recv`, in the order they arrived.
    incoming: Mutex<mpsc::Receiver<Message>>,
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
    /// A transport that will speak to `endpoint`.
    ///
    /// Nothing is sent until the client does its handshake.
    ///
    /// # Errors
    ///
    /// Returns a transport error when the HTTP client cannot be built, which is
    /// a failure of the TLS backend rather than of the endpoint.
    pub fn new(endpoint: impl Into<String>) -> McpResult<Self> {
        let client = Client::builder()
            .build()
            .map_err(|error| McpError::Transport(format!("could not build a client: {error}")))?;
        let (sender, receiver) = mpsc::channel(64);
        Ok(Self {
            client,
            endpoint: endpoint.into(),
            headers: HeaderMap::new(),
            session: Mutex::new(None),
            incoming: Mutex::new(receiver),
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
    /// Returns a transport error when the value is not a legal header value,
    /// which is what a token with a stray newline would be.
    pub fn with_header(mut self, name: &str, value: &str) -> McpResult<Self> {
        let name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
            .map_err(|error| McpError::Transport(format!("bad header name `{name}`: {error}")))?;
        let value = HeaderValue::from_str(value)
            .map_err(|error| McpError::Transport(format!("bad header value: {error}")))?;
        self.headers.insert(name, value);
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
        let task = tokio::spawn(async move {
            this.open_stream().await;
        });
        // The handle is kept so `close` can cancel the stream: a flag alone is
        // only read between reconnects, and a live SSE connection may never
        // give the loop another turn.
        if let Ok(mut slot) = self.stream_task.try_lock() {
            *slot = Some(task);
        }
    }

    /// Sets the deadline for one request.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.request_timeout = timeout;
        self
    }

    /// Sends one message and pushes whatever the server answers.
    async fn post(&self, message: Message) -> McpResult<()> {
        let mut request = self
            .client
            .post(&self.endpoint)
            .headers(self.headers.clone())
            .header(ACCEPT, ACCEPT_BOTH)
            .header(CONTENT_TYPE, "application/json")
            .timeout(self.request_timeout)
            .body(serde_json::to_string(&message)?);
        if let Some(session) = self.session.lock().await.clone() {
            request = request.header(SESSION_HEADER, session);
        }

        let response = request
            .send()
            .await
            .map_err(|error| request_error("request failed", error))?;
        let status = response.status();

        // The server names the session once, on the answer to `initialize`.
        if let Some(session) = response.headers().get(SESSION_HEADER) {
            if let Ok(session) = session.to_str() {
                *self.session.lock().await = Some(session.to_owned());
            }
        }

        // A notification or a response is accepted with no body at all.
        if status == StatusCode::ACCEPTED {
            return Ok(());
        }
        if status == StatusCode::NOT_FOUND {
            // The session expired; forgetting it lets the next handshake open a
            // new one, which is what the specification asks a client to do.
            *self.session.lock().await = None;
            return Err(McpError::Transport(
                "the server ended the session; a new handshake is needed".to_owned(),
            ));
        }
        if !status.is_success() {
            // An error body that cannot be read is not itself an error: the
            // status is the answer, and the body only explains it.
            let body = read_bounded(response).await.unwrap_or_default();
            return Err(McpError::Transport(format!(
                "the server answered {status}: {}",
                body.trim()
            )));
        }

        let stream = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with("text/event-stream"));
        if stream {
            self.read_sse(response, &self.post_event).await
        } else {
            // One JSON object, which may be a response or a server request. It
            // is read through the same bound as an error body: the server
            // decides how large its answer is.
            let bytes = read_bounded(response).await?;
            let value: Value = serde_json::from_str(&bytes)
                .map_err(|error| McpError::Transport(format!("bad answer body: {error}")))?;
            self.deliver(Message::from_value(value)?).await;
            Ok(())
        }
    }

    /// Reads an SSE stream to its end, pushing every message it carries.
    ///
    /// The framing is the shared [`SseDecoder`](norte_http::SseDecoder): it
    /// bounds a frame, keeps a character split between chunks whole, and
    /// reports an oversized event as an error instead of buffering without end.
    /// `cursor` is the stream's own last-event id, so a resume of one stream
    /// never reuses another's.
    async fn read_sse(
        &self,
        response: reqwest::Response,
        cursor: &Mutex<Option<String>>,
    ) -> McpResult<()> {
        let mut decoder = norte_http::SseDecoder::new();
        let mut stream = response;
        while let Some(chunk) = stream
            .chunk()
            .await
            .map_err(|error| McpError::Transport(format!("stream failed: {error}")))?
        {
            for event in decoder.push(&chunk) {
                let event = event
                    .map_err(|error| McpError::Transport(format!("bad SSE event: {error}")))?;
                if let Some(id) = &event.id {
                    *cursor.lock().await = Some(id.clone());
                }
                if let Some(message) = sse::message_of(&event)? {
                    self.deliver(message).await;
                }
            }
        }
        decoder
            .finish()
            .map_err(|error| McpError::Transport(format!("truncated SSE stream: {error}")))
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
        Ok(self.incoming.lock().await.recv().await)
    }

    async fn close(&self) -> McpResult<()> {
        self.streaming.store(false, Ordering::SeqCst);
        // The background stream is cancelled, not asked to notice a flag: a GET
        // held open by the server would never give its loop another turn.
        let task = self.stream_task.lock().await.take();
        if let Some(task) = task {
            task.abort();
        }
        // A session the client no longer needs is ended explicitly, which the
        // specification prefers over leaving it to time out.
        if let Some(session) = self.session.lock().await.clone() {
            let _ = self
                .client
                .delete(&self.endpoint)
                .headers(self.headers.clone())
                .header(SESSION_HEADER, session)
                .timeout(self.request_timeout)
                .send()
                .await;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../tests/unit/http_tests.rs"]
mod tests;
