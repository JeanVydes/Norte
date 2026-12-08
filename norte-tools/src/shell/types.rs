//! The request, the result and the limits a shell call is expressed with.

use super::{
    BTreeMap, BlobId, DateTime, Deserialize, Digest, Duration, JsonSchema, PathBuf, Serialize, Utc,
};

/// The shell [`ShellRequest::shell`] runs with unless it names another one.
pub const DEFAULT_SHELL: &str = "sh";

/// The shell a [`ShellRequest::shell`] field gets when it is omitted.
fn default_shell() -> String {
    DEFAULT_SHELL.to_owned()
}

/// What to run and how. Everything here is a *request*: each bound is clamped
/// against the host's [`crate::ShellLimits`], and no field can widen what the host
/// allows (FR-TOOL-BASH-1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
#[schemars(
    description = "The command to run and the bounds for it. The host caps the run time and the output size, so asking for more than it allows is clamped, not honoured."
)]
pub struct ShellRequest {
    /// The script to run, passed to the shell with `-c`.
    #[schemars(description = "The script to run.", example = &"cargo test")]
    pub script: String,
    /// The interpreter to run it with. `sh` when the request omits one.
    #[serde(default = "default_shell")]
    #[schemars(
        default = "default_shell",
        description = "The interpreter; defaults to sh."
    )]
    pub shell: String,
    /// Working directory for the process.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(example = &"/srv/app")]
    pub cwd: Option<PathBuf>,
    /// Variables to add to the process. The process does not inherit anything
    /// else, and a variable the host set cannot be overridden here
    /// (FR-TOOL-BASH-6).
    #[schemars(
        description = "Extra environment variables for the process. The process inherits nothing else, and a variable the host already set cannot be replaced here."
    )]
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// How long the process may run, in milliseconds. A value above the host's
    /// ceiling is clamped to it.
    ///
    /// Zero asks for no bound at all, which the host grants unless it turned
    /// [`crate::ShellLimits::allow_indefinite`] off, in which case the host's default
    /// applies because an unclamped zero would be a request to run forever.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "How long the process may run, in milliseconds. Above the host's ceiling it is clamped to it. Zero asks for no bound, which the host grants by default. A host may refuse it and apply its configured default timeout instead."
    )]
    pub timeout_ms: Option<u64>,
    /// Whether to answer without waiting for the process.
    ///
    /// A detached call returns at once with what has arrived — usually nothing —
    /// and the process keeps running. It is the same answer a host gives when it
    /// detaches a call from outside, so the host that reports the one can report
    /// the other: what the process writes from here on is the host's to hand on,
    /// and its bound and cancellation token still reach it.
    #[serde(default)]
    #[schemars(
        description = "Answer as soon as the process starts, instead of waiting for it to end. The process keeps running, and the host reports what it writes afterwards. Use it to start something long-lived and carry on; for anything you need the result of before continuing, leave it out."
    )]
    pub detach: bool,
    /// How many bytes of each stream the executor keeps. A value above the
    /// host's ceiling is clamped to it; the model sees at most
    /// [`crate::ShellLimits::max_model_bytes`] of it.
    #[schemars(
        description = "How many bytes of each stream to keep. Above the host's ceiling it is clamped to it, and what reaches you is capped further by the host."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_bytes: Option<usize>,
    /// Bytes for the process's standard input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdin: Option<String>,
    /// A blob holding standard input; takes precedence over `stdin`
    /// (FR-TOOL-BASH-1).
    #[schemars(description = "A blob holding the standard input; it wins over the inline stdin.")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdin_blob: Option<BlobId>,
    /// Merge stderr into stdout for both the live stream and the final text.
    #[serde(default)]
    pub merge_stderr: bool,
    /// Lines to include in the structured summary when they contain any of
    /// these literal patterns (FR-TOOL-BASH-3).
    #[schemars(
        description = "Report the lines that contain any of these literal strings in the structured summary."
    )]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub summary_patterns: Vec<String>,
    /// The last N lines of the output to include in the structured summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_lines: Option<usize>,
}

impl ShellRequest {
    /// A request that runs `script` through `shell`.
    #[must_use]
    pub fn shell(script: impl Into<String>) -> Self {
        Self {
            script: script.into(),
            shell: DEFAULT_SHELL.to_owned(),
            cwd: None,
            env: BTreeMap::new(),
            timeout_ms: None,
            detach: false,
            max_output_bytes: None,
            stdin: None,
            stdin_blob: None,
            merge_stderr: false,
            summary_patterns: Vec::new(),
            summary_lines: None,
        }
    }

    /// Runs the script through another shell.
    #[must_use]
    pub fn with_shell(mut self, shell: impl Into<String>) -> Self {
        self.shell = shell.into();
        self
    }

    /// A directory to run the process in.
    #[must_use]
    pub fn with_cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// Adds one environment variable.
    #[must_use]
    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.insert(key.into(), value.into());
        self
    }

    /// Sets the time bound.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout_ms = Some(u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX));
        self
    }

    /// Asks to answer without waiting for the process.
    #[must_use]
    pub fn with_detach(mut self) -> Self {
        self.detach = true;
        self
    }

    /// Sets how many bytes of each stream the executor keeps.
    #[must_use]
    pub fn with_output_cap(mut self, bytes: usize) -> Self {
        self.max_output_bytes = Some(bytes);
        self
    }

    /// Sets the process's standard input.
    #[must_use]
    pub fn with_stdin(mut self, stdin: impl Into<String>) -> Self {
        self.stdin = Some(stdin.into());
        self
    }

    /// Sets a blob as the standard input, which wins over [`with_stdin`] when
    /// both are set.
    ///
    /// [`with_stdin`]: Self::with_stdin
    #[must_use]
    pub fn with_stdin_blob(mut self, blob: BlobId) -> Self {
        self.stdin_blob = Some(blob);
        self
    }

    /// Merges stderr into stdout.
    #[must_use]
    pub fn merging_stderr(mut self) -> Self {
        self.merge_stderr = true;
        self
    }

    /// Includes the last `lines` lines of the output in the summary.
    #[must_use]
    pub fn with_summary_lines(mut self, lines: usize) -> Self {
        self.summary_lines = Some(lines);
        self
    }

    /// Reports the output lines containing `pattern` in the summary.
    #[must_use]
    pub fn with_summary_pattern(mut self, pattern: impl Into<String>) -> Self {
        self.summary_patterns.push(pattern.into());
        self
    }
}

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
    /// Standard output, redacted and bounded. When the executor had to cut
    /// something, this text carries a marker saying so.
    pub stdout: String,
    /// Standard error, redacted and bounded; empty when the request merged it.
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
    /// Why the *executor* failed, when it did: a spawn that did not happen, a
    /// wait that errored, a pipe that broke. The process's own diagnostics are
    /// in `stderr`, never here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Digest of the request as the executor judged it, with any declared
    /// secret already redacted.
    pub request_digest: Digest,
    /// Digest of the text this result carries.
    pub output_hash: Digest,
    /// When the process was started.
    pub started_at: DateTime<Utc>,
    /// When the invocation stopped.
    pub ended_at: DateTime<Utc>,
}

impl ShellOutput {
    pub(super) fn failed(
        code: ShellCode,
        reason: impl Into<String>,
        duration: Duration,
        request_digest: Digest,
        started_at: DateTime<Utc>,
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
            ended_at: Utc::now(),
        }
    }
}
