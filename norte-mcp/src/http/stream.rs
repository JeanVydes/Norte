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
        if self.streaming.swap(true, Ordering::SeqCst) {
            return;
        }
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
        request
            .headers
            .append("accept", ACCEPT_STREAM)
            .map_err(|error| McpError::Transport(error.to_string()))?;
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
            200..=299 => self.read_sse(response, &self.get_event).await,
            status => Err(McpError::Transport(format!("the stream answered {status}"))),
        }
    }
}
