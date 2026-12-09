//! Structured ownership of the receive loop and its bounded answer writes.

use std::sync::Arc;
use tokio::task::JoinSet;

use super::{Connection, Terminal};
use crate::jsonrpc::codes::METHOD_NOT_FOUND;
use crate::transport::{MessageSender, Transport};
use crate::{McpError, McpResult, Message, Response, RpcError};

const MAX_ANSWERS: usize = 8;

pub(super) async fn run(
    mut transport: impl Transport,
    writer: Arc<dyn MessageSender>,
    connection: Connection,
) {
    let mut answers = JoinSet::<McpResult<()>>::new();
    let cause = 'connection: loop {
        // A completed writer must not cancel a partly-read stdio frame.
        let next = connection.while_open(transport.recv());
        tokio::pin!(next);
        let read = loop {
            tokio::select! {
                biased;
                finished = answers.join_next(), if !answers.is_empty() => {
                    if !matches!(finished, Some(Ok(Ok(())))) { break 'connection Terminal::Failed; }
                }
                read = &mut next => break read,
            }
        };
        match read {
            Ok(Some(Message::Response(response))) => {
                let id = response.id.clone();
                connection.answer(&id, response.into_result());
            }
            Ok(Some(Message::Request(request))) => {
                // Waiting for capacity here could block the very consumer the writers need.
                if answers.len() >= MAX_ANSWERS {
                    break Terminal::Saturated;
                }
                let writer = Arc::clone(&writer);
                answers.spawn(async move {
                    let error = RpcError::new(METHOD_NOT_FOUND, "unsupported client method", None);
                    writer
                        .send(Message::Response(Response::error(request.id, error)))
                        .await
                });
            }
            Ok(Some(Message::Notification(_))) => {}
            Ok(None) | Err(McpError::Closed) => break Terminal::Closed,
            Err(McpError::SessionExpired) => break Terminal::SessionExpired,
            Err(_) => break Terminal::Failed,
        }
    };
    connection.finish(cause);
    // Dropping the set also aborts all its children if this future itself is cancelled.
    answers.shutdown().await;
}
