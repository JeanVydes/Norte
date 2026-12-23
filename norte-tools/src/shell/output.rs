//! Structured outcome types returned by [`super::ShellTool`].

use super::{Deserialize, Digest, Duration, PathBuf, Serialize, Timestamp};

/// How an invocation ended. The distinction is what tells a model whether to
/// retry, to change the command, or to give up (FR-TOOL-BASH-4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ShellCode {
    /// The process exited zero and its output was read whole.
    Success,
    /// The process exited non-zero, of its own accord.
    NonZeroExit,
    /// The process died from a signal the executor did not send.
    Signaled,
    /// The host's time bound was reached and the process group was killed.
    Timeout,
    /// The caller cancelled and the process group was killed.
    Cancelled,
    /// The caller stopped waiting and the process was left running.
    Detached,
    /// The request itself could not be served (an unresolvable stdin blob).
    InvalidInput,
    /// The requested capability (such as PTY) is disabled or unsupported here.
    Unsupported,
    /// The process never started.
    SpawnFailed,
    /// The executor could not spawn, wait for, or read the process.
    IoError,
}

/// The structured outcome of one invocation (FR-TOOL-BASH-3): what the process
/// wrote, how it ended, and the digests that make it auditable
/// (FR-TOOL-BASH-8).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellOutput {
    /// How the invocation ended.
    pub code: ShellCode,
    /// The process's exit code, when it exited on its own.
    pub exit_code: Option<i32>,
    /// The signal that ended the process, when one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<i32>,
    /// Standard output (or combined terminal output in PTY mode), redacted and bounded.
    pub stdout: String,
    /// Standard error, redacted and bounded; empty when merged or in PTY mode.
    pub stderr: String,
    /// How long the process ran, in milliseconds.
    pub duration_ms: u64,
    /// Bytes the process wrote in total, across both streams, whether or not
    /// they were kept.
    pub bytes_read: usize,
    /// Whether any of what the process wrote was left out of this result.
    pub truncated: bool,
    /// The directory the process ran in, when the request named one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    /// The optional machine-readable summary (FR-TOOL-BASH-3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Why the *executor* failed, when it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Digest of the request as the executor judged it, with declared secrets redacted.
    pub request_digest: Digest,
    /// Digest of the text this result carries.
    pub output_hash: Digest,
    /// When the process was started.
    pub started_at: Timestamp,
    /// When the invocation stopped.
    pub ended_at: Timestamp,
}

impl ShellOutput {
    pub(super) fn failed(
        code: ShellCode,
        reason: impl Into<String>,
        duration: Duration,
        request_digest: Digest,
        started_at: Timestamp,
    ) -> Self {
        Self {
            code,
            exit_code: None,
            signal: None,
            stdout: String::new(),
            stderr: String::new(),
            duration_ms: u64::try_from(duration.as_millis()).unwrap_or(u64::MAX),
            bytes_read: 0,
            truncated: false,
            cwd: None,
            summary: None,
            reason: Some(reason.into()),
            request_digest,
            output_hash: Digest::of(&[]),
            started_at,
            ended_at: Timestamp::now(),
        }
    }
}
