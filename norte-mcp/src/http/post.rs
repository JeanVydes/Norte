//! Each POST owns its own response and matches its originating request.
//! POST resumption is not implemented: never reuse the GET cursor or replay a POST.
use futures_util::StreamExt as _;
use norte_core::sync::lock_or_recover;

use super::limits::{SESSION_HEADER, read_bounded};
use super::{HttpResponse, Wire, sse};
use crate::transport::MessageSender;
use crate::{McpError, McpResult, Message, RequestId};

pub(super) fn content_type(resp: &HttpResponse, expected: &str) -> bool {
    resp.head
        .header("content-type")
        .and_then(|v| v.split(';').next())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case(expected))
}

impl Wire {
    pub(super) async fn answer(
        &self,
        response: HttpResponse,
        expected: &RequestId,
        init: bool,
    ) -> McpResult<()> {
        let session = if init {
            response
                .head
                .header(SESSION_HEADER)
                .map(|s| {
                    if s.is_empty() || !s.bytes().all(|b| (0x21..=0x7e).contains(&b)) {
                        Err(McpError::Protocol("invalid MCP session identifier".into()))
                    } else {
                        Ok(s.to_owned())
                    }
                })
                .transpose()?
        } else {
            None
        };
        let message = if content_type(&response, "text/event-stream") {
            self.read_sse(response, Some(expected), &mut None)
                .await?
                .ok_or_else(|| McpError::Protocol("POST stream ended before its response".into()))?
        } else if content_type(&response, "application/json") {
            Message::from_value(serde_json::from_str(&read_bounded(response).await?)?)?
        } else {
            return Err(McpError::Protocol(
                "request requires JSON or SSE response".into(),
            ));
        };
        if !matches!(&message, Message::Response(r) if &r.id == expected) {
            return Err(McpError::Protocol(
                "POST answer did not match its request".into(),
            ));
        }
        if let Some(value) = session {
            // Only the successful initialize response can establish this immutable session.
            if matches!(&message,Message::Response(r) if r.error.is_none()) {
                self.connection.if_open(|| {
                    let mut current = lock_or_recover(&self.session);
                    if current.is_some() {
                        return Err(McpError::Protocol("session already initialized".into()));
                    }
                    *current = Some(value);
                    Ok(())
                })?;
            }
        }
        self.incoming.send(message).await
    }

    pub(super) async fn read_sse(
        &self,
        response: HttpResponse,
        expected: Option<&RequestId>,
        cursor: &mut Option<String>,
    ) -> McpResult<Option<Message>> {
        let mut decoder = norte_http::SseDecoder::new();
        let mut body = response.body;
        while let Some(chunk) = body.next().await {
            let chunk = match chunk {
                Ok(bytes) => bytes,
                Err(_) if expected.is_none() => return Ok(None), // reconnect GET at its delivered cursor
                Err(error) => return Err(error.into()),
            };
            for event in decoder.push(&chunk) {
                let event =
                    event.map_err(|e| McpError::Transport(format!("bad SSE event: {e}")))?;
                if let Some(message) = sse::message_of(&event)? {
                    match &message {
                        Message::Response(r) if expected == Some(&r.id) => {
                            return Ok(Some(message));
                        }
                        Message::Response(_) => {
                            return Err(McpError::Protocol(
                                "response on the wrong MCP stream".into(),
                            ));
                        }
                        _ => self.incoming.send(message).await?,
                    }
                }
                if let Some(id) = event.id {
                    *cursor = (!id.is_empty()).then_some(id);
                }
            }
        }
        decoder
            .finish()
            .map_err(|e| McpError::Transport(format!("truncated SSE stream: {e}")))?;
        Ok(None)
    }
}
