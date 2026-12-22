//! The flagship tool of the suite: a bounded command executor.
//!
//! The executor runs one program or one shell script, streams what it writes,
//! keeps that output bounded, and reports a structured outcome (FR-TOOL-BASH-1
//! to FR-TOOL-BASH-8). Four properties shape the code:
//!
//! * **The host bounds; the request may only ask for less.** Timeouts, output
//!   caps and the size of the text that reaches the model come from
//!   [`ShellLimits`]; a request that asks for more is clamped, never obeyed.
//! * **The host decides; the request cannot widen.** The process starts from the
//!   host's environment and cannot override a variable the host set, and the
//!   secrets the host declares are redacted from output, from the live stream
//!   and from the audit record whether the request likes it or not.
//! * **The process group does not outlive its owner.** On timeout, on
//!   cancellation, when a pipe will not close, and when the owning handle or
//!   future is dropped, the whole group is killed. Callers that want a process
//!   to outlive a turn call [`ShellTool::start`] and retain the returned
//!   [`ShellHandle`]; there are no detached background spawns inside the SDK.
//! * **Authorization is not the executor's business.** A request can name any
//!   program, so deciding which commands may run belongs to the host's approval
//!   ledger and policies (FR-APPR-1, FR-POL-1). A sandbox is a lower-level
//!   abstraction than running a tool, so the suite ships none.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use jiff::Timestamp;
use norte_core::sync::lock_or_recover;
use norte_core::{
    BlobId, BlobStore, Cancellation, Digest, Error, FnExecutor, Part, Result, ToolContext,
    ToolDeclaration, ToolMetadata, ToolOutput, ToolProgress, ToolStream,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::time::timeout as with_timeout;

mod capture;
mod decode;
mod exec;
mod handle;
mod redact;
mod snapshot;
mod waiting;

mod limits;
mod output;
mod pty;
mod pty_control;
mod pty_io;
mod pty_session;
mod pty_types;
mod renderer;
mod terminal;
mod terminal_ring;
mod types;

pub use handle::{ShellHandle, ShellSnapshot, ShellSnapshotReader, ShellStart};
pub use limits::ShellLimits;
pub use output::{ShellCode, ShellOutput};
pub use pty_control::TerminalControl;
pub use pty_types::{
    PtyLimits, PtyOptions, PtySize, ShellControlKey, ShellMode, ShellProjection,
    TerminalControlError, TerminalView,
};
pub use renderer::{PlainShellRenderer, ShellRenderer};
pub use terminal::TerminalReader;
pub use types::{DEFAULT_SHELL, ShellRequest};
mod audit;
mod process;
mod results;
mod runner;

use audit::audit;
pub use audit::shell_tool;
use process::{Signal, kill_group};
use results::{describe_command, render, stdin_code};
pub use runner::{CommandRunner, GroupTerminator, LocalRunner, Spawned, Terminator};

use capture::{Captured, Decode, Decoded, SharedCapture, StreamReader, StreamRole};
use decode::{Clock, decode};
use redact::{redact, redact_bytes, redact_value};

/// The flagship tool of the default suite: a production-grade command executor.
///
/// It runs a shell script and nothing else. A program with arguments is a shell
/// script too — `cargo test` is one — so the schema is flat and there is no
/// variant for the model to get wrong: no discriminator to forget, no `args`
/// array that only applies half the time.
#[norte_core::tool(
    name = "shell",
    description = "Run a shell script. Returns exit status, bounded stdout/stderr and a structured summary. It is a real shell, so pipes, redirection, variables and && all work."
)]
#[derive(Clone)]
pub struct ShellTool {
    limits: ShellLimits,
    renderer: Arc<dyn ShellRenderer>,
    runner: Arc<dyn CommandRunner>,
    blobs: Option<Arc<dyn BlobStore>>,
    env: BTreeMap<String, String>,
    secrets: Arc<[String]>,
}

impl ShellTool {
    /// A command tool with the default limits, the plain renderer and no blob
    /// store.
    #[must_use]
    pub fn new() -> Self {
        Self {
            limits: ShellLimits::default(),
            renderer: Arc::new(PlainShellRenderer),
            runner: Arc::new(LocalRunner),
            blobs: None,
            env: BTreeMap::new(),
            secrets: Arc::from(Vec::new()),
        }
    }

    /// Sets the host's bounds.
    #[must_use]
    pub fn with_limits(mut self, limits: ShellLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Sets the renderer that shapes the text the model receives.
    #[must_use]
    pub fn with_renderer(mut self, renderer: Arc<dyn ShellRenderer>) -> Self {
        self.renderer = renderer;
        self
    }

    /// Sets where the commands run.
    ///
    /// The default is [`LocalRunner`], a process on this host. A host that
    /// needs its commands elsewhere — a sandbox, an SSH connection, a container
    /// — implements [`CommandRunner`] and passes it here: the tool's bounds,
    /// redaction, audit record and result shape are the same wherever the
    /// process runs.
    #[must_use]
    pub fn with_runner(mut self, runner: Arc<dyn CommandRunner>) -> Self {
        self.runner = runner;
        self
    }

    /// Supplies the blob store, so a `stdin_blob` can be resolved
    /// (FR-TOOL-BASH-1).
    #[must_use]
    pub fn with_blobs(mut self, blobs: Arc<dyn BlobStore>) -> Self {
        self.blobs = Some(blobs);
        self
    }

    /// The environment every process starts from. A request may add variables
    /// but cannot replace one of these (FR-TOOL-BASH-6).
    #[must_use]
    pub fn with_env(mut self, env: BTreeMap<String, String>) -> Self {
        self.env = env;
        self
    }

    /// The values to redact. Redaction is always on: a secret declared here is
    /// replaced in the model's text, in the live stream and in the audit
    /// record, whatever the request asks for (FR-TOOL-BASH-6). Longer secrets
    /// are redacted first, so overlapping ones cannot leave a tail behind.
    #[must_use]
    pub fn with_secrets(mut self, secrets: impl IntoIterator<Item = impl Into<String>>) -> Self {
        let mut secrets: Vec<String> = secrets.into_iter().map(Into::into).collect();
        secrets.retain(|secret| !secret.is_empty());
        secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
        secrets.dedup();
        self.secrets = Arc::from(secrets);
        self
    }

    /// Turns the tool into a declaration the core registry accepts.
    #[must_use]
    pub fn into_declaration(self) -> ToolDeclaration<ShellRequest> {
        ToolDeclaration::new(Self::NAME, Self::DESCRIPTION, Arc::new(self))
    }

    /// The time bound for this request, or `None` when it asked for none and the
    /// host allows that.
    ///
    /// Three cases, in order: no bound requested and allowed; a bound asked for,
    /// clamped to the host's ceiling; and everything else, which gets the host's
    /// default. A request of `0` asks for no bound — a zero-millisecond run would
    /// kill every process before it started, so the number would be useless as
    /// anything but a sentinel — and it is granted unless
    /// [`ShellLimits::allow_indefinite`] is off.
    ///
    /// `None` is not "no limit by accident": a call with no bound runs until it
    /// ends, is cancelled, or is detached, and the caller has no way to make the
    /// difference between it and a hung one. That is why the host can turn it off.
    fn timeout(&self, request: &ShellRequest) -> Option<Duration> {
        let Some(millis) = request.timeout_ms else {
            return Some(self.limits.default_timeout);
        };
        // Zero is the sentinel, and it is granted only where the host said so.
        // Everywhere else it falls through to the default beside it, because a
        // request that asked for no bound and was refused still has to be given
        // one.
        if millis == 0 {
            return if self.limits.allow_indefinite {
                None
            } else {
                Some(self.limits.default_timeout)
            };
        }
        Some(Duration::from_millis(millis).min(self.limits.max_timeout))
    }

    /// The capture cap for this request, clamped to the host's ceiling.
    fn output_cap(&self, request: &ShellRequest) -> usize {
        request
            .max_output_bytes
            .unwrap_or(self.limits.max_output_bytes)
            .min(self.limits.max_output_bytes)
    }

    /// The request with every declared secret replaced, for the audit digest:
    /// a digest of the raw request would leak a secret to anyone who can guess
    /// the rest of it.
    fn digest(&self, request: &ShellRequest) -> Result<Digest> {
        let mut value = serde_json::to_value(request)?;
        redact_value(&mut value, &self.secrets);
        Ok(Digest::of_json(&value))
    }

    async fn stdin(&self, request: &ShellRequest) -> Result<Vec<u8>> {
        if let Some(id) = request.stdin_blob {
            let blobs = self.blobs.as_ref().ok_or_else(|| {
                Error::InvalidInput(
                    "command: a stdin_blob needs a blob store, none is configured".to_owned(),
                )
            })?;
            return blobs.get(id).await;
        }
        Ok(request.stdin.clone().unwrap_or_default().into_bytes())
    }

    /// The command a local runner would start: the interpreter, the script,
    /// the host's environment and the request's working directory.
    fn build_command(&self, request: &ShellRequest) -> Command {
        let mut command = Command::new(&request.shell);
        command.arg("-c").arg(&request.script);
        command.env_clear();
        for (key, value) in &self.env {
            command.env(key, value);
        }
        for (key, value) in &request.env {
            if !self.env.contains_key(key) {
                command.env(key, value);
            }
        }
        if let Some(cwd) = &request.cwd {
            command.current_dir(cwd);
        }
        command
    }

    fn report(&self, output: &ShellOutput, command_line: &str) -> Result<ToolOutput> {
        audit(output, command_line);
        render(&*self.renderer, output)
    }
}

mod tool;

#[cfg(test)]
#[path = "../../tests/unit/shell/tests/mod.rs"]
mod tests;
