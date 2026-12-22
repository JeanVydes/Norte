//! Owned handle for one started shell process and all of its helper tasks.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use jiff::Timestamp;
use norte_core::sync::lock_or_recover;
use norte_core::{Cancellation, Digest, Result, ToolContext, ToolOutput};
use tokio::process::Child;
use tokio::task::JoinHandle;
use tokio::time::timeout as with_timeout;

use super::waiting::{Streams, Wait, Waited};
use super::{
    Captured, Clock, Decode, ShellCode, ShellLimits, ShellOutput, ShellRenderer, ShellRequest,
    Signal, Terminator, audit, decode, kill_group, render,
};

/// Redacted, bounded output snapshot read while a shell process is still alive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellSnapshot {
    /// Standard output captured so far, redacted and bounded.
    pub stdout: String,
    /// Standard error captured so far, redacted and bounded.
    pub stderr: String,
    /// Elapsed milliseconds since process start.
    pub duration_ms: u64,
    /// Total bytes observed across both streams so far.
    pub bytes_read: usize,
    /// Whether any output was truncated to stay within configured caps.
    pub truncated: bool,
}

/// Result of attempting to start a shell process via [`super::ShellTool::start`].
#[allow(
    clippy::large_enum_variant,
    reason = "start returns either the owned handle or the complete failed ShellOutput without extra boxing"
)]
pub enum ShellStart {
    /// The process and its supervised helper tasks started and belong to this handle.
    Started(ShellHandle),
    /// The process could not start (cancelled before spawn, bad stdin, or spawn failure).
    Failed(ShellOutput),
}

/// Cheap cloneable handle for reading redacted, bounded output snapshots while
/// a [`ShellHandle`] is being waited on by another task.
#[derive(Clone)]
pub struct ShellSnapshotReader {
    snapshot: (Arc<Mutex<Captured>>, Arc<Mutex<Captured>>),
    request: ShellRequest,
    limits: ShellLimits,
    clock: Clock,
    cap: usize,
}

impl ShellSnapshotReader {
    /// Reads the bounded, redacted output captured so far without waiting for exit.
    #[must_use]
    pub fn snapshot(&self) -> ShellSnapshot {
        let stdout = lock_or_recover(&self.snapshot.0).clone();
        let stderr = lock_or_recover(&self.snapshot.1).clone();
        let decoded = decode(&Decode {
            request: &self.request,
            stdout: &stdout,
            stderr: &stderr,
            merged: None,
            cap: self.cap,
            budget: self.limits.max_model_bytes,
        });
        ShellSnapshot {
            stdout: decoded.stdout,
            stderr: decoded.stderr,
            duration_ms: self.clock.elapsed_ms(),
            bytes_read: decoded.bytes_read,
            truncated: decoded.truncated,
        }
    }
}

/// Owned handle to one running shell process, its pipe readers, and its stdin writer.
///
/// Unlike detached background spawns, the caller owns every task associated with
/// the process. Dropping a `ShellHandle` without awaiting [`Self::wait`] signals
/// termination of the process group and aborts its helper tasks so nothing leaks.
pub struct ShellHandle {
    pub(super) child: Option<Child>,
    pub(super) pid: Option<u32>,
    pub(super) terminator: Option<Box<dyn Terminator>>,
    pub(super) stdin_task: Option<JoinHandle<()>>,
    pub(super) streams: Option<Streams>,
    pub(super) snapshot: (Arc<Mutex<Captured>>, Arc<Mutex<Captured>>),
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
            snapshot: (Arc::clone(&self.snapshot.0), Arc::clone(&self.snapshot.1)),
            request: self.request.clone(),
            limits: self.limits,
            clock: self.clock,
            cap: self.cap,
        }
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
        let stdout = lock_or_recover(&self.snapshot.0).clone();
        let stderr = lock_or_recover(&self.snapshot.1).clone();
        let decoded = decode(&Decode {
            request: &self.request,
            stdout: &stdout,
            stderr: &stderr,
            merged: None,
            cap: self.cap,
            budget: self.limits.max_model_bytes,
        });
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
    /// group when stopped, drains stdin/stdout/stderr tasks within configured
    /// bounds, audits, and returns the settled [`ShellOutput`].
    pub async fn wait(mut self) -> ShellOutput {
        let Some(mut child) = self.child.take() else {
            return ShellOutput::failed(
                ShellCode::IoError,
                "process handle was already consumed",
                self.clock.started.elapsed(),
                self.clock.digest,
                self.clock.started_at,
            );
        };
        let Some(mut terminator) = self.terminator.take() else {
            return ShellOutput::failed(
                ShellCode::IoError,
                "process terminator was already consumed",
                self.clock.started.elapsed(),
                self.clock.digest,
                self.clock.started_at,
            );
        };
        let remaining = self
            .timeout
            .map(|bound| bound.saturating_sub(self.clock.started.elapsed()));
        let waited = wait_owned(
            &mut child,
            &mut terminator,
            remaining,
            self.limits.grace,
            &self.cancellation,
        )
        .await;
        if let Some(stdin_task) = self.stdin_task.take() {
            let abort = stdin_task.abort_handle();
            if with_timeout(self.limits.drain, stdin_task).await.is_err() {
                abort.abort();
            }
        }
        let Some(streams) = self.streams.take() else {
            return ShellOutput::failed(
                ShellCode::IoError,
                "process streams were already consumed",
                self.clock.started.elapsed(),
                self.clock.digest,
                self.clock.started_at,
            );
        };
        let drained = streams
            .drain(
                self.limits.drain,
                &self.context,
                self.request.merge_stderr,
                self.pid,
                &mut child,
                &mut terminator,
            )
            .await;
        let output = super::results::finish_output(&self, &waited, &drained);
        audit(&output, &self.command_line);
        output
    }
}

impl Drop for ShellHandle {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            kill_group(self.pid, Signal::Kill, &mut child);
        }
        if let Some(stdin_task) = self.stdin_task.take() {
            stdin_task.abort();
        }
        if let Some(streams) = self.streams.take() {
            streams.stdout_task.abort();
            streams.stderr_task.abort();
        }
    }
}

async fn wait_owned(
    child: &mut Child,
    terminator: &mut Box<dyn Terminator>,
    deadline: Option<Duration>,
    grace: Duration,
    cancellation: &Cancellation,
) -> Waited {
    let bounded = async move {
        match deadline {
            Some(bound) => tokio::time::sleep(bound).await,
            None => std::future::pending::<()>().await,
        }
    };
    let (status, how) = tokio::select! {
        status = child.wait() => (status, Wait::Exited),
        () = bounded => (terminator.terminate(child, grace).await, Wait::TimedOut),
        () = cancellation.cancelled() => (terminator.terminate(child, grace).await, Wait::Cancelled),
    };
    Waited { status, how }
}
