//! The GET stream the server uses for messages it starts itself, and its
//! resume loop.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use super::limits::{ACCEPT_STREAM, LAST_EVENT_HEADER, SESSION_HEADER};
use super::{HttpMethod, HttpTransport};
use crate::error::{McpError, McpResult};

impl HttpTransport {
    /// Opens the stream the server uses for messages it starts itself.
    ///
    /// A server that offers none answers 405, which is not an error: it simply
    /// has nothing to say on its own.
    pub(super) async fn open_stream(self: &Arc<Self>) {
        // The handle is kept so `close` can cancel the stream: a flag alone is
        // only read between reconnects, and a live SSE connection may never
        // give the loop another turn. It is taken before anything runs, so two
        // calls cannot each think they opened the stream.
        let mut slot = self.stream_task.lock().await;
        if slot.is_some() || self.streaming.swap(true, Ordering::SeqCst) {
            return;
        }
        let this = Arc::clone(self);
        let task = tokio::spawn(async move {
            this.stream_until_closed().await;
        });
        *slot = Some(task);
        drop(slot);
    }

    /// Keeps the GET stream open until it is closed, resuming it after each end.
    async fn stream_until_closed(self: Arc<Self>) {
        while self.streaming.load(Ordering::SeqCst) {
            if let Err(error) = self.get_stream().await {
                tracing::debug!(%error, "the MCP server stream ended");
            }
            if !self.streaming.load(Ordering::SeqCst) {
                break;
            }
            // A dropped stream is resumed after a pause, with the last event id
            // so the server can replay what was missed.
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// One GET of the server's stream, until it ends or fails.
    async fn get_stream(&self) -> McpResult<()> {
        let mut request = self.request(&self.endpoint)?;
        request.method = HttpMethod::Get;
        // `accept` is a field of the request: the transport reads it there.
        ACCEPT_STREAM.clone_into(&mut request.accept);
        if let Some(session) = self.session.lock().await.clone() {
            request
                .headers
                .append(SESSION_HEADER, session)
                .map_err(|error| McpError::Transport(error.to_string()))?;
        }
        if let Some(last) = self.get_event.lock().await.clone() {
            request
                .headers
                .append(LAST_EVENT_HEADER, last)
                .map_err(|error| McpError::Transport(error.to_string()))?;
        }
        let response = self.transport.send(request).await?;
        match response.head.status {
            // The server does not offer a stream: nothing to keep open.
            405 => {
                self.streaming.store(false, Ordering::SeqCst);
                Ok(())
            }
            // The session is gone: it is forgotten and the stream stops, as a
            // POST's 404 does, so the next handshake opens a new one instead of
            // reconnecting to a session the server no longer knows.
            404 => {
                *self.session.lock().await = None;
                self.streaming.store(false, Ordering::SeqCst);
                Err(McpError::Transport(
                    "the server ended the session; a new handshake is needed".to_owned(),
                ))
            }
            200..=299 => self.read_sse(response, &self.get_event).await,
            status => Err(McpError::Transport(format!("the stream answered {status}"))),
        }
    }
}
