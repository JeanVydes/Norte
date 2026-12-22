//! The request, the result and the limits a shell call is expressed with.

use super::pty_types::{PtyOptions, ShellMode};
use super::{BTreeMap, BlobId, Deserialize, Duration, JsonSchema, PathBuf, Serialize};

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
    /// Whether the caller requests immediate return with a running process.
    ///
    /// Supported by hosts that call [`crate::ShellTool::start`] and retain the
    /// returned [`crate::ShellHandle`]. Direct [`norte_core::FnExecutor`] calls
    /// return [`super::ShellCode::InvalidInput`] instead of spawning an unowned task.
    #[serde(default)]
    #[schemars(
        description = "Answer as soon as the process starts, instead of waiting for it to end. The host retains ownership of the running process and reports its outcome later."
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
    /// Process I/O backend (`pipes` by default, or `pty` when opted in).
    #[serde(default)]
    pub mode: ShellMode,
    /// Optional PTY configuration (initial size and `TERM`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pty: Option<PtyOptions>,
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
            mode: ShellMode::Pipes,
            pty: None,
        }
    }

    /// Requests interactive PTY mode with optional initial size and `TERM`.
    #[must_use]
    pub fn with_pty(mut self, options: PtyOptions) -> Self {
        self.mode = ShellMode::Pty;
        self.pty = Some(options);
        self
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
