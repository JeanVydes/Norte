//! Child-process transport. Stdout is owned by the reader, stdin by the sender.
use std::ffi::OsStr;
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use norte_core::sync::lock_or_recover;
use tokio::io::BufReader;
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex as AsyncMutex;
use tokio::task::JoinHandle;

use super::{
    Connection, FrameWriter, MessageSender, Terminal, Transport, drain_stderr, read_framed,
};
use crate::{McpError, McpResult, Message};

/// A transport over a child's newline-delimited JSON on stdin/stdout.
pub struct StdioTransport {
    writer: Arc<Writer>,
    stdout: BufReader<ChildStdout>,
    stderr: Option<JoinHandle<()>>,
}

struct Writer {
    stdin: AsyncMutex<(FrameWriter, ChildStdin)>,
    child: Mutex<Option<Child>>,
    connection: Connection,
}

impl StdioTransport {
    /// Spawns a program with piped standard streams.
    ///
    /// # Errors
    /// Returns the spawn or pipe error.
    pub fn spawn(program: impl AsRef<OsStr>, args: &[String]) -> McpResult<Self> {
        let mut command = Command::new(program);
        command.args(args);
        Self::from_command(command)
    }

    /// Spawns an already configured command, overriding its standard streams.
    ///
    /// # Errors
    /// Returns the spawn or pipe error.
    pub fn from_command(mut command: Command) -> McpResult<Self> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| McpError::Transport("missing child stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| McpError::Transport("missing child stdout".into()))?;
        let stderr = child
            .stderr
            .take()
            .map(|pipe| tokio::spawn(drain_stderr(pipe)));
        let connection = Connection::default();
        let writer = Arc::new(Writer {
            stdin: AsyncMutex::new((FrameWriter::for_connection(connection.clone()), stdin)),
            child: Mutex::new(Some(child)),
            connection,
        });
        Ok(Self {
            writer,
            stdout: BufReader::new(stdout),
            stderr,
        })
    }

    /// The child's process id, if available.
    #[must_use]
    pub fn id(&self) -> Option<u32> {
        lock_or_recover(&self.writer.child)
            .as_ref()
            .and_then(Child::id)
    }
}

#[async_trait]
impl MessageSender for Writer {
    async fn send(&self, message: Message) -> McpResult<()> {
        self.connection
            .while_open(async {
                let mut pipe = self.stdin.lock().await;
                let (guard, stdin) = &mut *pipe;
                guard.write(stdin, &message).await
            })
            .await
    }

    async fn shutdown(&self) -> McpResult<()> {
        self.connection.finish(Terminal::Closed);
        let child = lock_or_recover(&self.child).take();
        if let Some(mut child) = child {
            let _ = child.start_kill();
            child.wait().await?;
        }
        Ok(())
    }
}

#[async_trait]
impl Transport for StdioTransport {
    fn connection(&self) -> Connection {
        self.writer.connection.clone()
    }
    fn sender(&self) -> Arc<dyn MessageSender> {
        self.writer.clone()
    }
    async fn recv(&mut self) -> McpResult<Option<Message>> {
        self.writer
            .connection
            .while_open(read_framed(&mut self.stdout))
            .await
    }
}

impl Drop for StdioTransport {
    fn drop(&mut self) {
        self.writer.connection.finish(Terminal::Closed);
        if let Some(task) = self.stderr.take() {
            task.abort();
        }
        if let Some(child) = lock_or_recover(&self.writer.child).as_mut() {
            let _ = child.start_kill();
        }
    }
}
