//! Parsing of one Server-Sent Events block into an MCP message.

use norte_http::SseEvent as Decoded;

use crate::error::McpResult;
use crate::jsonrpc::Message;

/// The message one decoded SSE event carries, when it carries one.
///
/// The framing, the size bound and the UTF-8 decoding belong to the shared
/// [`SseDecoder`](norte_http::SseDecoder); this only turns an event's data into
/// the JSON-RPC message MCP puts there.
pub(super) fn message_of(event: &Decoded) -> McpResult<Option<Message>> {
    if event.data.trim().is_empty() {
        return Ok(None);
    }
    let value = serde_json::from_str(&event.data)?;
    Message::from_value(value).map(Some)
}
