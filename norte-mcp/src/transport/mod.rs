//! Message transports.
//!
//! MCP is transport-agnostic; this crate ships the two that need no extra
//! dependency. [`StdioTransport`] speaks the newline-delimited `JSON` framing of
//! a child process, and [`ChannelTransport`] is a fully in-process pair used for
//! embedding and for tests. Both share one [`Transport`] trait, so a host that
//! needs a different channel (a socket, a browser bridge) can implement it
//! without touching the client or the server.
//!
//! The framing is its own module: it bounds a frame and a stderr line, and it
//! is what a pipe transport reads and writes.

use async_trait::async_trait;
#[cfg(not(target_arch = "wasm32"))]
use std::ffi::OsStr;
#[cfg(not(target_arch = "wasm32"))]
use std::process::Stdio;
#[cfg(not(target_arch = "wasm32"))]
use tokio::io::BufReader;
#[cfg(not(target_arch = "wasm32"))]
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
#[cfg(not(target_arch = "wasm32"))]
use tokio::sync::Mutex;
#[cfg(not(target_arch = "wasm32"))]
use tokio::task::JoinHandle;

use crate::error::{McpError, McpResult};
use crate::jsonrpc::Message;

#[cfg(not(target_arch = "wasm32"))]
mod framing;

#[cfg(not(target_arch = "wasm32"))]
pub use framing::{FrameWriter, MAX_FRAME_BYTES, drain_stderr, read_framed, write_framed};

/// A bidirectional stream of MCP messages.
///
/// Implementations must allow one concurrent reader and one concurrent writer:
/// the client drives a read loop while calls send, so `send` and `recv` may run
/// at the same time.
#[async_trait]
pub trait Transport: Send + Sync + 'static {
    /// Encodes and writes one message.
    ///
    /// # Errors
    ///
    /// Returns a transport error when the message cannot be encoded or the
    /// underlying channel is closed.
    async fn send(&self, message: Message) -> McpResult<()>;

    /// Reads the next message, or `None` at end of stream.
    ///
    /// # Errors
    ///
    /// Returns a transport or protocol error when a frame cannot be read or
    /// decoded.
    async fn recv(&self) -> McpResult<Option<Message>>;

    /// Releases any resources held by the transport.
    ///
    /// # Errors
    ///
    /// Returns a transport error when the channel cannot be closed cleanly.
    async fn close(&self) -> McpResult<()> {
        Ok(())
    }
}

/// An in-process transport pair.
///
/// [`ChannelTransport::pair`] returns two ends; each sends to the other. It is
/// the transport used by the crate's tests and by hosts that embed an MCP server
/// directly in the same process.
///
/// The queues are bounded: a producer that is faster than its consumer waits
/// instead of growing the process's memory without end, which is the same
/// backpressure a pipe or a socket gives. The default capacity is
/// [`DEFAULT_CHANNEL_CAPACITY`], and [`pair_with_capacity`](Self::pair_with_capacity)
/// sets another.
pub struct ChannelTransport {
    outgoing: tokio::sync::mpsc::Sender<Message>,
    incoming: tokio::sync::Mutex<tokio::sync::mpsc::Receiver<Message>>,
}

/// How many messages one direction of a [`ChannelTransport`] holds before its
/// sender waits.
pub const DEFAULT_CHANNEL_CAPACITY: usize = 64;

impl ChannelTransport {
    /// Creates a connected pair of transports with the default capacity.
    #[must_use]
    pub fn pair() -> (Self, Self) {
        Self::pair_with_capacity(DEFAULT_CHANNEL_CAPACITY)
    }

    /// Creates a connected pair whose queues hold at most `capacity` messages.
    ///
    /// A capacity of zero would make every send wait for a receiver that is
    /// never polled, so it is raised to one.
    #[must_use]
    pub fn pair_with_capacity(capacity: usize) -> (Self, Self) {
        let capacity = capacity.max(1);
        let (left_tx, left_rx) = tokio::sync::mpsc::channel(capacity);
        let (right_tx, right_rx) = tokio::sync::mpsc::channel(capacity);
        (
            Self {
                outgoing: left_tx,
                incoming: tokio::sync::Mutex::new(right_rx),
            },
            Self {
                outgoing: right_tx,
                incoming: tokio::sync::Mutex::new(left_rx),
            },
        )
    }
}

#[async_trait]
impl Transport for ChannelTransport {
    async fn send(&self, message: Message) -> McpResult<()> {
        self.outgoing
            .send(message)
            .await
            .map_err(|_| McpError::Closed)
    }

    async fn recv(&self) -> McpResult<Option<Message>> {
        // The guard is held across the wait on purpose: an in-process channel
        // has no I/O to serialize, and the `Transport` contract allows one
        // reader, so this lock is what enforces that rather than a hazard. A
        // socket transport that must not hold one across I/O owns its reader
        // instead, as `HttpTransport` does with its queue.
        Ok(self.incoming.lock().await.recv().await)
    }
}

/// A transport over a child process's stdin and stdout.
///
/// Framing is newline-delimited `JSON`, as MCP prescribes for stdio. The child is
/// killed on drop, and its stderr is drained to the `tracing` log so a chatty
/// server never blocks on a full pipe.
#[cfg(not(target_arch = "wasm32"))]
pub struct StdioTransport {
    /// The child, held while it runs: `None` once it was closed, so a second
    /// close has nothing to kill and says so.
    child: Mutex<Option<Child>>,
    stdin: Mutex<ChildStdin>,
    /// The frame guard of the stdin pipe: a write cut short by a cancellation
    /// breaks it, so no later frame is appended to a partial one.
    writer: Mutex<FrameWriter>,
    stdout: Mutex<BufReader<ChildStdout>>,
    stderr_task: Option<JoinHandle<()>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl StdioTransport {
    /// Spawns `program` with `args`, wiring its standard streams.
    ///
    /// # Errors
    ///
    /// Returns [`McpError::Io`] when the process cannot be spawned or one of its
    /// streams is unavailable.
    pub fn spawn(program: impl AsRef<OsStr>, args: &[String]) -> McpResult<Self> {
        let mut command = Command::new(program);
        command.args(args);
        Self::from_command(command)
    }

    /// Spawns a pre-configured command, overriding its standard streams.
    ///
    /// # Errors
    ///
    /// Returns [`McpError::Io`] when the process cannot be spawned or one of its
    /// streams is unavailable.
    pub fn from_command(mut command: Command) -> McpResult<Self> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = command.spawn()?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| McpError::Transport("child has no stdin".to_owned()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| McpError::Transport("child has no stdout".to_owned()))?;
        let stderr_task = child
            .stderr
            .take()
            .map(|stderr| tokio::spawn(drain_stderr(stderr)));
        Ok(Self {
            child: Mutex::new(Some(child)),
            stdin: Mutex::new(stdin),
            writer: Mutex::new(FrameWriter::new()),
            stdout: Mutex::new(BufReader::new(stdout)),
            stderr_task,
        })
    }

    /// The operating-system process id of the child, when it is still running.
    #[must_use]
    pub fn id(&self) -> Option<u32> {
        self.child
            .try_lock()
            .ok()
            .and_then(|child| child.as_ref().and_then(Child::id))
    }
}

#[async_trait]
#[cfg(not(target_arch = "wasm32"))]
impl Transport for StdioTransport {
    async fn send(&self, message: Message) -> McpResult<()> {
        // The stdin handle is owned while the write runs: only one writer exists,
        // so the lock is what keeps the frame whole, and it is held for the
        // write's own awaits rather than across an unrelated one. The guard
        // beside it remembers a write that was cancelled part way.
        let mut stdin = self.stdin.lock().await;
        let mut writer = self.writer.lock().await;
        writer.write(&mut *stdin, &message).await
    }

    async fn recv(&self) -> McpResult<Option<Message>> {
        let mut stdout = self.stdout.lock().await;
        read_framed(&mut *stdout).await
    }

    async fn close(&self) -> McpResult<()> {
        // The child handle is taken out of its slot first, so the lock covers
        // one move and not the wait for the process to exit.
        let mut child = {
            let mut slot = self.child.lock().await;
            slot.take()
        }
        .ok_or_else(|| McpError::Transport("the child was already closed".to_owned()))?;
        // The guard was a temporary of the block, so it is released before the
        // process is waited for: the lock covers the move, not the wait.
        if let Err(error) = child.start_kill() {
            tracing::debug!(%error, "mcp child was already gone");
        }
        let _ = child.wait().await;
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for StdioTransport {
    fn drop(&mut self) {
        if let Some(task) = self.stderr_task.take() {
            task.abort();
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/transport_tests.rs"]
mod tests;
