//! What a POST's answer means for MCP, and how its stream is read.
//!
//! The statuses are MCP's, not the transport's: the port hands over every
//! answer, and this is where `202`, `404` and a stream are told apart.

use serde_json::Value;
use tokio::sync::Mutex;

use super::limits::{SESSION_HEADER, read_bounded};
use super::sse;
use super::{HttpResponse, HttpTransport};
use crate::error::{McpError, McpResult};
use crate::jsonrpc::Message;

impl HttpTransport {
    /// What a POST's answer means for MCP.
    ///
    /// The statuses are MCP's, not the transport's: the port hands over every
    /// answer, and this is where `202`, `404` and a stream are told apart.
    pub(super) async fn handle(&self, response: HttpResponse) -> McpResult<()> {
        let status = response.head.status;
        // The server names the session once, on the answer to `initialize`.
        if let Some(session) = response.head.header(SESSION_HEADER) {
            *self.session.lock().await = Some(session.to_owned());
        }
        match status {
            // A notification or a response is accepted with no body at all.
            202 => return Ok(()),
            404 => {
                // The session expired; forgetting it lets the next handshake
                // open a new one, which is what the specification asks a client
                // to do. The background GET stream is tied to that session, so
                // it is ended here too instead of reconnecting to a session the
                // server no longer knows.
                *self.session.lock().await = None;
                self.stop_stream().await;
                return Err(McpError::Transport(
                    "the server ended the session; a new handshake is needed".to_owned(),
                ));
            }
            200..=299 => {}
            _ => {
                let body = read_bounded(response).await.unwrap_or_default();
                return Err(McpError::Transport(format!(
                    "the server answered {status}: {}",
                    body.trim()
                )));
            }
        }
        let stream = response
            .head
            .header("content-type")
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
    pub(super) async fn read_sse(
        &self,
        response: HttpResponse,
        cursor: &Mutex<Option<String>>,
    ) -> McpResult<()> {
        let mut decoder = norte_http::SseDecoder::new();
        let mut body = response.body;
        while let Some(chunk) = futures_util::StreamExt::next(&mut body).await {
            let chunk = chunk?;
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
}
