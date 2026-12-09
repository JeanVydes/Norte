//! Bidirectional message transports: a shareable writer and one owned reader.

use std::sync::Arc;

use async_trait::async_trait;

pub use crate::client::{Connection, Terminal};
use crate::{McpResult, Message};
mod queue;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use queue::{BUDGET, encode};
pub(crate) use queue::{Queue, QueueReader};

#[cfg(not(target_arch = "wasm32"))]
mod framing;
#[cfg(not(target_arch = "wasm32"))]
mod stdio;
#[cfg(not(target_arch = "wasm32"))]
pub use framing::{FrameWriter, MAX_FRAME_BYTES, drain_stderr, read_framed, write_framed};
#[cfg(not(target_arch = "wasm32"))]
pub use stdio::StdioTransport;

/// The sending capability; many operations may share one sender.
#[async_trait]
pub trait MessageSender: Send + Sync + 'static {
    /// Sends one message. A permanently broken writer must finish its connection.
    ///
    /// # Errors
    /// Returns the write or protocol error.
    async fn send(&self, message: Message) -> McpResult<()>;

    /// Completes resource cleanup after local cancellation. Must be idempotent.
    ///
    /// # Errors
    /// Returns a local or remote cleanup error.
    async fn shutdown(&self) -> McpResult<()> {
        Ok(())
    }
}

/// One connected transport. The read loop takes this value by ownership; only
/// the sender and the connection's cancellation capability can be shared.
#[async_trait]
pub trait Transport: Send + 'static {
    /// The sender of this connection.
    fn sender(&self) -> Arc<dyn MessageSender>;
    /// The connection authority shared with its writer and reader.
    fn connection(&self) -> Connection;
    /// Reads one message, or returns `None` at clean EOF.
    ///
    /// # Errors
    /// Returns a terminal, decoding or I/O error.
    async fn recv(&mut self) -> McpResult<Option<Message>>;
}

/// An in-process pair with bounded slots and a per-direction byte budget.
pub struct ChannelTransport {
    outgoing: Arc<ChannelWriter>,
    incoming: QueueReader,
}

struct ChannelWriter {
    queue: Queue,
    peer: Connection,
    connection: Connection,
}

#[async_trait]
impl MessageSender for ChannelWriter {
    async fn send(&self, message: Message) -> McpResult<()> {
        self.connection
            .while_open(self.peer.while_open(self.queue.send(message)))
            .await
    }
    async fn shutdown(&self) -> McpResult<()> {
        self.connection.finish(Terminal::Closed);
        Ok(())
    }
}

/// Default number of queued messages in one direction.
pub const DEFAULT_CHANNEL_CAPACITY: usize = 64;

impl ChannelTransport {
    /// Creates connected ends with the default queue capacity.
    #[must_use]
    pub fn pair() -> (Self, Self) {
        Self::pair_with_capacity(DEFAULT_CHANNEL_CAPACITY)
    }

    /// Sets the number of slots per direction, clamped to the per-direction byte budget.
    #[must_use]
    pub fn pair_with_capacity(capacity: usize) -> (Self, Self) {
        let (left, left_rx) = Queue::new(capacity);
        let (right, right_rx) = Queue::new(capacity);
        let a = Connection::default();
        let b = Connection::default();
        (
            Self {
                outgoing: Arc::new(ChannelWriter {
                    queue: left,
                    peer: b.clone(),
                    connection: a.clone(),
                }),
                incoming: right_rx,
            },
            Self {
                outgoing: Arc::new(ChannelWriter {
                    queue: right,
                    peer: a,
                    connection: b,
                }),
                incoming: left_rx,
            },
        )
    }
}

#[async_trait]
impl Transport for ChannelTransport {
    fn connection(&self) -> Connection {
        self.outgoing.connection.clone()
    }
    fn sender(&self) -> Arc<dyn MessageSender> {
        self.outgoing.clone()
    }
    async fn recv(&mut self) -> McpResult<Option<Message>> {
        self.outgoing
            .connection
            .while_open(self.outgoing.peer.while_open(self.incoming.recv()))
            .await
            .or_else(|e| match e {
                crate::McpError::Closed => Ok(None),
                e => Err(e),
            })
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../tests/unit/transport_tests.rs"]
mod tests;

impl Drop for ChannelTransport {
    fn drop(&mut self) {
        self.outgoing.connection.finish(Terminal::Closed);
    }
}
