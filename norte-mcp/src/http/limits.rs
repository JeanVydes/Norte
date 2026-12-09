//! The names and limits of the Streamable HTTP transport, and the bounded
//! reading of what a server sends back.
//!
//! A server decides how large its answer is, so every body read here is bounded
//! instead of materialized whole.

use norte_http::HttpResponse;

use crate::error::{McpError, McpResult};

/// The header a server uses to name the session it opened.
pub(super) const SESSION_HEADER: &str = "mcp-session-id";
/// The header a client uses to resume a stream it lost.
pub(super) const LAST_EVENT_HEADER: &str = "last-event-id";
/// What a POST accepts: one JSON object, or a stream of events.
pub(super) const ACCEPT_BOTH: &str = "application/json, text/event-stream";
/// What a GET accepts: only a stream of events.
pub(super) const ACCEPT_STREAM: &str = "text/event-stream";

/// The largest answer body kept before refusing it.
const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

/// Reads a response body to its end, bounded.
///
/// # Errors
///
/// Returns a transport error when the body cannot be read or passes the bound.
pub(super) async fn read_bounded(response: HttpResponse) -> McpResult<String> {
    use futures_util::StreamExt as _;

    let mut body = response.body;
    let mut bytes = Vec::new();
    while let Some(chunk) = body.next().await {
        let chunk = chunk?;
        if bytes.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
            return Err(McpError::Transport(format!(
                "the answer body exceeds the {MAX_RESPONSE_BYTES} byte limit"
            )));
        }
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes).map_err(|_| McpError::Protocol("MCP body is not UTF-8".into()))
}
