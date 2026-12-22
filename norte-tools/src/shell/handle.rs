//! Owned handle for one started shell process and all of its helper tasks.

use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use norte_core::{Cancellation, Digest, Result, ToolContext, ToolOutput};
use tokio::process::Child;
use tokio::task::JoinHandle;
use tokio::time::timeout as with_timeout;

use super::pty_control::{PtyController, TerminalControl};
pub use super::pty_types::{PtySize, ShellControlKey, TerminalControlError};
pub use super::snapshot::{ShellSnapshot, ShellSnapshotReader, ShellStart};
use super::snapshot::{SnapshotSources, decode_snapshot};
use super::terminal::TerminalReader;
use super::waiting::{Streams, Wait, Waited, wait_owned};
use super::{
    Clock, ShellCode, ShellLimits, ShellOutput, ShellRenderer, ShellRequest, Signal, Terminator,
    audit, kill_group, render,
};

/// Owned handle to one running shell process, its pipe readers, and its stdin writer.
///
/// Unlike detached background spawns, the caller owns every task associated with
/// the process. Dropping a `ShellHandle` — or dropping an in-flight [`Self::wait`]
/// future — signals termination of the process group and aborts its helper tasks.
pub struct ShellHandle {
    pub(super) child: Option<Child>,
    pub(super) pid: Option<u32>,
    pub(super) pty_session: Option<u32>,
    pub(super) terminator: Option<Box<dyn Terminator>>,
    pub(super) stdin_task: Option<JoinHandle<()>>,
    pub(super) streams: Option<Streams>,
    pub(super) snapshot: SnapshotSources,
    pub(super) pty: Option<PtyController>,
    pub(super) terminal: Option<TerminalReader>,
    pub(super) request: ShellRequest,
    pub(super) limits: ShellLimits,
    pub(super) renderer: Arc<dyn ShellRenderer>,
    pub(super) context: ToolContext,
    pub(super) clock: Clock,
    pub(super) command_line: String,
    pub(super) cap: usize,
    pub(super) timeout: Option<Duration>,
    pub(super) cancellation: Cancellation,
}

impl ShellHandle {
    /// Requests termination of this process group using the handle's own token.
    pub fn cancel(&self) {
        self.cancellation.cancel();
    }

    /// Returns whether cancellation has already been signalled for this handle.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancellation.is_cancelled()
    }

    /// Returns the operating-system process identifier when reported by the runner.
    #[must_use]
    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// Returns a cloneable reader that can observe live output snapshots while
    /// another task awaits [`Self::wait`].
    #[must_use]
    pub fn snapshot_reader(&self) -> ShellSnapshotReader {
        ShellSnapshotReader {
            snapshot: (
                Arc::clone(&self.snapshot.0),
                Arc::clone(&self.snapshot.1),
                self.snapshot.2.clone(),
            ),
            request: self.request.clone(),
            limits: self.limits,
            clock: self.clock,
            cap: self.cap,
        }
    }

    /// Returns a cloneable cursor/screen reader for PTY handles.
    #[must_use]
    pub fn terminal_reader(&self) -> Option<TerminalReader> {
        self.terminal.clone()
    }

    /// Returns a cloneable control handle for interacting while `wait()` runs elsewhere.
    #[must_use]
    pub fn terminal_control(&self) -> Option<TerminalControl> {
        self.pty.clone().map(TerminalControl::new)
    }
    /// Sends bytes to a PTY through its bounded ordered queue.
    ///
    /// # Errors
    /// Returns [`TerminalControlError`] on pipe mode, oversize, backpressure, or close.
    pub fn write_input(&self, bytes: Vec<u8>) -> std::result::Result<(), TerminalControlError> {
        self.pty
            .as_ref()
            .ok_or(TerminalControlError::NotPty)?
            .write_bytes(bytes)
    }

    /// Sends a typed control key to a PTY.
    ///
    /// # Errors
    /// Returns [`TerminalControlError`] on pipe mode, backpressure, or close.
    pub fn send_key(&self, key: ShellControlKey) -> std::result::Result<(), TerminalControlError> {
        self.pty
            .as_ref()
            .ok_or(TerminalControlError::NotPty)?
            .send_key(key)
    }

    /// Sends `Ctrl+C` (`\x03`) without cancelling the shell handle.
    ///
    /// # Errors
    /// Returns [`TerminalControlError`] on pipe mode, backpressure, or close.
    pub fn interrupt(&self) -> std::result::Result<(), TerminalControlError> {
        self.send_key(ShellControlKey::CtrlC)
    }

    /// Resizes a PTY session and its virtual screen projection.
    ///
    /// # Errors
    /// Returns [`TerminalControlError`] on pipe mode, backpressure, or close.
    pub fn resize(&self, size: PtySize) -> std::result::Result<(), TerminalControlError> {
        self.pty
            .as_ref()
            .ok_or(TerminalControlError::NotPty)?
            .resize(size)
    }

    /// Reads the bounded, redacted output captured so far without waiting for exit.
    #[must_use]
    pub fn snapshot(&self) -> ShellSnapshot {
        self.snapshot_reader().snapshot()
    }

    /// Builds a [`ShellOutput`] reporting [`ShellCode::Detached`] with the output
    /// captured so far, without stopping or consuming the running process.
    #[must_use]
    pub fn detached_output(&self) -> ShellOutput {
        let decoded = decode_snapshot(
            &self.snapshot,
            &self.request,
            self.cap,
            self.limits.max_model_bytes,
        );
        let mut output_hash = decoded.stdout.as_bytes().to_vec();
        output_hash.extend_from_slice(decoded.stderr.as_bytes());
        ShellOutput {
            code: ShellCode::Detached,
            exit_code: None,
            signal: None,
            stdout: decoded.stdout,
            stderr: decoded.stderr,
            duration_ms: self.clock.elapsed_ms(),
            bytes_read: decoded.bytes_read,
            truncated: decoded.truncated,
            cwd: self.request.cwd.clone(),
            summary: decoded.summary,
            reason: Some(
                "the caller stopped waiting; the process is still running and what it \
                 writes from now on is not part of this result"
                    .to_owned(),
            ),
            request_digest: self.clock.digest,
            output_hash: Digest::of(&output_hash),
            started_at: self.clock.started_at,
            ended_at: Timestamp::now(),
        }
    }

    /// Audits and renders a [`ShellOutput`] using this handle's configured renderer.
    ///
    /// # Errors
    /// Returns an error if serializing the structured summary fails.
    pub fn render_output(&self, output: &ShellOutput) -> Result<ToolOutput> {
        audit(output, &self.command_line);
        render(&*self.renderer, output)
    }

    /// Waits for exit, timeout, or handle cancellation, terminates the process
    /// group before returning, drains stdin/stdout/stderr tasks within configured
    /// bounds, audits, and returns the settled [`ShellOutput`].
    ///
    /// Every owned handle stays inside `self` across all suspension points so
    /// dropping the returned future still kills the process group and aborts
    /// all helper tasks.
    pub async fn wait(mut self) -> ShellOutput {
        let waited = self.wait_process().await;
        if let Some(pty) = self.pty.take() {
            pty.close();
        }
        self.drain_stdin().await;
        let drained = match (
            self.streams.as_mut(),
            self.child.as_mut(),
            self.terminator.as_mut(),
        ) {
            (Some(streams), Some(child), Some(terminator)) => {
                streams
                    .drain(
                        self.limits.drain,
                        &self.context,
                        self.request.merge_stderr,
                        self.pid,
                        waited.how,
                        child,
                        terminator,
                    )
                    .await
            }
            _ => {
                return self.clock.failed(
                    ShellCode::IoError,
                    "process handle resources were already consumed",
                );
            }
        };
        // Process group cleanup, reader draining, and disarm have completed.
        if let Some(terminal) = self.terminal.as_ref() {
            if !drained.complete {
                terminal.mark_eof(true);
            }
            terminal.freeze();
        }
        self.child = None;
        self.terminator = None;
        self.stdin_task = None;
        self.streams = None;
        let output = super::results::finish_output(&self, &waited, &drained);
        audit(&output, &self.command_line);
        output
    }

    async fn wait_process(&mut self) -> Waited {
        let (Some(child), Some(terminator)) = (self.child.as_mut(), self.terminator.as_mut())
        else {
            return Waited {
                status: Err(std::io::Error::other("process handle was already consumed")),
                how: Wait::Exited,
            };
        };
        let remaining = self
            .timeout
            .map(|bound| bound.saturating_sub(self.clock.started.elapsed()));
        wait_owned(
            child,
            terminator,
            remaining,
            self.limits.grace,
            &self.cancellation,
            self.pty_session,
        )
        .await
    }

    async fn drain_stdin(&mut self) {
        let timed_out = match self.stdin_task.as_mut() {
            Some(task) => with_timeout(self.limits.drain, task).await.is_err(),
            None => false,
        };
        if let Some(task) = self.stdin_task.take() {
            if timed_out {
                task.abort();
            }
        }
    }
}

impl Drop for ShellHandle {
    fn drop(&mut self) {
        if let Some(terminal) = self.terminal.as_ref() {
            terminal.mark_eof(true);
            terminal.freeze();
        }
        if let Some(pty) = self.pty.take() {
            pty.close();
        }
        if let Some(sid) = self.pty_session {
            super::pty_session::kill_session_members(sid);
        }
        if let Some(mut child) = self.child.take() {
            kill_group(self.pid, Signal::Kill, &mut child);
        }
        if let Some(t) = self.stdin_task.take() {
            t.abort();
        }
        if let Some(s) = self.streams.take() {
            s.stdout_task.abort();
            s.stderr_task.abort();
        }
    }
}
