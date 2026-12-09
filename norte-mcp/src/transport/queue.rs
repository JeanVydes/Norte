//! Per-direction limits on both message count and serialized bytes.

use std::io::{self, Write};
use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};

use super::MessageSender;
use crate::{McpError, McpResult, Message};

pub(crate) const BUDGET: usize = 16 * 1024 * 1024;
type Frame = (Vec<u8>, OwnedSemaphorePermit);

/// Writes JSON without first allocating an unbounded intermediate string.
pub(crate) fn encode(message: &Message, max: usize) -> McpResult<Vec<u8>> {
    struct Buffer {
        bytes: Vec<u8>,
        max: usize,
    }
    impl Write for Buffer {
        fn write(&mut self, input: &[u8]) -> io::Result<usize> {
            if input.len() > self.max.saturating_sub(self.bytes.len()) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "MCP frame exceeds its byte limit",
                ));
            }
            self.bytes.extend_from_slice(input);
            Ok(input.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut buffer = Buffer {
        bytes: Vec::new(),
        max,
    };
    serde_json::to_writer(&mut buffer, message)?;
    Ok(buffer.bytes)
}

pub(crate) struct Queue {
    sender: mpsc::Sender<Frame>,
    budget: Arc<Semaphore>,
}
pub(crate) struct QueueReader(mpsc::Receiver<Frame>);

impl Queue {
    pub(crate) fn new(capacity: usize) -> (Self, QueueReader) {
        let (sender, receiver) = mpsc::channel(capacity.clamp(1, 1024));
        (
            Self {
                sender,
                budget: Arc::new(Semaphore::new(BUDGET)),
            },
            QueueReader(receiver),
        )
    }
}

#[async_trait]
impl MessageSender for Queue {
    async fn send(&self, message: Message) -> McpResult<()> {
        let slot = self.sender.reserve().await.map_err(|_| McpError::Closed)?;
        let bytes = encode(&message, BUDGET)?;
        let size = u32::try_from(bytes.len()).map_err(|_| McpError::Overloaded)?;
        // Never park with an allocated frame waiting for the byte budget.
        let credit = self
            .budget
            .clone()
            .try_acquire_many_owned(size)
            .map_err(|_| McpError::Overloaded)?;
        slot.send((bytes, credit));
        Ok(())
    }
}

impl QueueReader {
    pub(crate) async fn recv(&mut self) -> McpResult<Option<Message>> {
        let Some((bytes, _credit)) = self.0.recv().await else {
            return Ok(None);
        };
        Message::from_value(serde_json::from_slice(&bytes)?).map(Some)
    }
}
