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
//! * **The process group does not outlive the call.** On timeout, on
//!   cancellation, when a pipe will not close and when the future is dropped,
//!   the whole group is killed. A call a host allowed to run unbounded is the
//!   one exception, and it is not really one: nothing bounds *it*, but the same
//!   guard, the same cancellation token and the same drop still kill its group.
//!   A detached call is the other exception, and this one is by request: the
//!   group outlives the call because that is what detaching asks for. What it
//!   does not escape is the host: the bound the request asked for still ends it,
//!   and the cancellation token still kills the group, so a detach is never a
//!   process nothing can reach.
//! * **Authorization is not the executor's business.** A request can name any
//!   program, so deciding which commands may run belongs to the host's approval
//!   ledger and policies (FR-APPR-1, FR-POL-1). A sandbox is a lower-level
//!   abstraction than running a tool, so the suite ships none.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use norte_core::sync::lock_or_recover;
use norte_core::{
    BlobId, BlobStore, Cancellation, Digest, Error, FnExecutor, Part, Result, ToolContext,
    ToolDeclaration, ToolMetadata, ToolOutput, ToolProgress, ToolStream,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::time::timeout as with_timeout;

mod capture;
mod decode;
mod exec;
mod redact;
mod waiting;

mod types;

pub use types::{ShellCode, ShellOutput, ShellRequest};
mod audit;
mod process;
mod results;
mod runner;

use audit::audit;
pub use audit::shell_tool;
use process::{Signal, kill_group};
use results::{append, describe_command, outcome, render, stdin_code, wait_reason};
pub use runner::{CommandRunner, GroupTerminator, LocalRunner, Spawned, Terminator};

use capture::{Captured, Decode, Decoded, SharedCapture, StreamReader, StreamRole};
use decode::{Clock, decode};
use redact::{redact, redact_bytes, redact_value};

/// The shell [`ShellRequest::shell`] runs with unless it names another one.
pub const DEFAULT_SHELL: &str = "sh";

/// The shell a [`ShellRequest::shell`] field gets when it is omitted.
fn default_shell() -> String {
    DEFAULT_SHELL.to_owned()
}

/// What a redacted secret becomes in output, progress and the audit record.
const REDACTED: &[u8] = b"[redacted]";

/// How much one read from a pipe asks for.
const READ_BUFFER: usize = 8192;

/// Packs a [`ShellOutput`] into the text and structure the model receives.
pub trait ShellRenderer: Send + Sync {
    /// Packs `output` into the text the model receives.
    fn render(&self, output: &ShellOutput) -> String;
}

/// The default context renderer: enough for a model to decide what to do next.
#[derive(Clone, Copy, Debug, Default)]
pub struct PlainShellRenderer;

impl ShellRenderer for PlainShellRenderer {
    fn render(&self, output: &ShellOutput) -> String {
        use std::fmt::Write as _;

        let mut rendered = String::new();
        let _ = writeln!(rendered, "code: {:?}", output.code);
        let _ = writeln!(rendered, "exit_code: {:?}", output.exit_code);
        if let Some(signal) = output.signal {
            let _ = writeln!(rendered, "signal: {signal}");
        }
        let _ = writeln!(rendered, "duration_ms: {}", output.duration_ms);
        let _ = writeln!(rendered, "bytes_read: {}", output.bytes_read);
        if output.truncated {
            rendered.push_str("truncated: true\n");
        }
        if let Some(cwd) = &output.cwd {
            let _ = writeln!(rendered, "cwd: {}", cwd.display());
        }
        if let Some(reason) = &output.reason {
            let _ = writeln!(rendered, "reason: {reason}");
        }
        if !output.stdout.is_empty() {
            rendered.push_str("stdout:\n");
            rendered.push_str(&output.stdout);
            if !output.stdout.ends_with('\n') {
                rendered.push('\n');
            }
        }
        if !output.stderr.is_empty() {
            rendered.push_str("stderr:\n");
            rendered.push_str(&output.stderr);
            if !output.stderr.ends_with('\n') {
                rendered.push('\n');
            }
        }
        if let Some(summary) = &output.summary {
            rendered.push_str("summary:\n");
            rendered.push_str(summary);
        }
        rendered
    }
}

/// The host's bounds for every invocation: the executor's answers to "how long
/// may this run", "how much may it write" and "how long do I wait for the pipes
/// once it is gone".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShellLimits {
    /// Used when the request does not ask for a time bound.
    pub default_timeout: Duration,
    /// Ceiling for a request's `timeout_ms`.
    pub max_timeout: Duration,
    /// Whether a request of `0` is granted, meaning no bound at all.
    ///
    /// On by default. A call with no bound cannot be told from a hung one by
    /// whoever is waiting, so a host that needs that distinction turns this off
    /// and every zero gets the host's default bound. The process stays the
    /// host's to kill: the group guard, the cancellation token and the detach
    /// token reach it exactly as they do a bounded call.
    pub allow_indefinite: bool,
    /// How long a signalled process group has to leave before it is killed.
    pub grace: Duration,
    /// How long to wait for the output pipes once the process has been reaped.
    /// A process that leaves a child holding them cannot stall the call.
    pub drain: Duration,
    /// Bytes kept per stream, and the ceiling for a request's
    /// `max_output_bytes`.
    pub max_output_bytes: usize,
    /// Bytes of each stream (and of the summary) that reach the model; what is
    /// left out is elided around both ends with a marker.
    pub max_model_bytes: usize,
    /// Bytes of the *last* output kept for the summary's tail, whatever
    /// [`Self::max_output_bytes`] kept at the front.
    pub tail_bytes: usize,
}

impl Default for ShellLimits {
    fn default() -> Self {
        Self {
            default_timeout: Duration::from_secs(120),
            max_timeout: Duration::from_secs(600),
            allow_indefinite: true,
            grace: Duration::from_secs(2),
            drain: Duration::from_secs(2),
            max_output_bytes: 1024 * 1024,
            max_model_bytes: 32 * 1024,
            tail_bytes: 64 * 1024,
        }
    }
}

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

    /// The answer to a call that was detached while it ran.
    ///
    /// It reports what has arrived, not what the process will produce: the
    /// process is still alive and its output belongs to whoever detached it.
    /// The exit status is absent because there is none yet — the call did not
    /// end, it was let go of.
    #[allow(clippy::too_many_arguments)]
    fn detached_output(
        &self,
        request: &ShellRequest,
        snapshot: &(Arc<Mutex<Captured>>, Arc<Mutex<Captured>>),
        cap: usize,
        clock: &Clock,
        command_line: &str,
    ) -> Result<ToolOutput> {
        let stdout = lock_or_recover(&snapshot.0).clone();
        let stderr = lock_or_recover(&snapshot.1).clone();
        // A detached call does not report the merged view: its reader is still
        // writing into it, and two streams reported apart say more than one
        // that is still filling up.
        let merged = None;
        let decoded = decode(&Decode {
            request,
            stdout: &stdout,
            stderr: &stderr,
            merged: merged.as_ref(),
            cap,
            budget: self.limits.max_model_bytes,
        });
        let mut output_hash = decoded.stdout.as_bytes().to_vec();
        output_hash.extend_from_slice(decoded.stderr.as_bytes());
        let output = ShellOutput {
            code: ShellCode::Detached,
            exit_code: None,
            signal: None,
            stdout: decoded.stdout,
            stderr: decoded.stderr,
            duration_ms: clock.elapsed_ms(),
            bytes_read: decoded.bytes_read,
            truncated: decoded.truncated,
            cwd: request.cwd.clone(),
            summary: decoded.summary,
            reason: Some(
                "the caller stopped waiting; the process is still running and what it \
                 writes from now on is not part of this result"
                    .to_owned(),
            ),
            request_digest: clock.digest,
            output_hash: Digest::of(&output_hash),
            started_at: clock.started_at,
            ended_at: Utc::now(),
        };
        self.report(&output, command_line)
    }

    fn report(&self, output: &ShellOutput, command_line: &str) -> Result<ToolOutput> {
        audit(output, command_line);
        render(&*self.renderer, output)
    }
}

impl Default for ShellTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl FnExecutor<ShellRequest, ToolOutput> for ShellTool {
    async fn call(&self, request: ShellRequest) -> Result<ToolOutput> {
        self.run(&ToolContext::new(), &request).await
    }

    async fn call_with_context(
        &self,
        context: &ToolContext,
        request: ShellRequest,
    ) -> Result<ToolOutput> {
        self.run(context, &request).await
    }
}

#[cfg(test)]
#[path = "../../tests/unit/shell/tests/mod.rs"]
mod tests;
