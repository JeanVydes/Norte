//! The GET stream the server uses for messages it starts itself, and its resume loop.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use reqwest::StatusCode;

use super::HttpTransport;
use super::{ACCEPT, ACCEPT_STREAM, LAST_EVENT_HEADER, SESSION_HEADER};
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
        let mut request = self
            .client
            .get(&self.endpoint)
            .headers(self.headers.clone())
            .header(ACCEPT, ACCEPT_STREAM);
        if let Some(session) = self.session.lock().await.clone() {
            request = request.header(SESSION_HEADER, session);
        }
        if let Some(last) = self.get_event.lock().await.clone() {
            request = request.header(LAST_EVENT_HEADER, last);
        }
        let response = request
            .send()
            .await
            .map_err(|error| super::request_error("stream request failed", error))?;
        if response.status() == StatusCode::METHOD_NOT_ALLOWED {
            // The server does not offer a stream: nothing to keep open.
            self.streaming.store(false, Ordering::SeqCst);
            return Ok(());
        }
        if !response.status().is_success() {
            return Err(McpError::Transport(format!(
                "the stream answered {}",
                response.status()
            )));
        }
        self.read_sse(response, &self.get_event).await
    }
}
