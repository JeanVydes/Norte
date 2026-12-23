//! Running a command: starting an owned [`ShellHandle`] and its pipe readers.

use super::handle::{ShellHandle, ShellStart};
use super::waiting::Streams;
use super::{
    Arc, AsyncWriteExt, Captured, Clock, Mutex, Result, SharedCapture, ShellCode, ShellRequest,
    ShellTool, StreamReader, StreamRole, ToolContext, ToolOutput, describe_command, redact, render,
    stdin_code,
};

impl ShellTool {
    /// Starts a shell process and returns an owned [`ShellHandle`] whose lifetime
    /// is governed exclusively by `cancellation`, its request timeout, and handle
    /// drop — never detached from ownership.
    ///
    /// Returns [`ShellStart::Failed`] when cancelled before spawn, when stdin
    /// resolution fails, or when the runner fails to spawn the process.
    ///
    /// # Errors
    /// Returns an error if serializing the redacted request digest fails.
    pub async fn start(
        &self,
        request: &ShellRequest,
        context: &ToolContext,
        cancellation: super::Cancellation,
    ) -> Result<ShellStart> {
        let clock = Clock::start(self.digest(request)?);
        let command_line = redact(
            &describe_command(&request.shell, &request.script),
            &self.secrets,
        );
        if request.mode == super::pty_types::ShellMode::Pty && !self.limits.pty.enabled {
            return Ok(ShellStart::Failed(clock.failed(
                ShellCode::Unsupported,
                "interactive PTY mode is disabled by host limits",
            )));
        }
        if cancellation.is_cancelled() {
            return Ok(ShellStart::Failed(clock.failed(
                ShellCode::Cancelled,
                "cancelled before the process started",
            )));
        }
        let stdin = match self.stdin(request).await {
            Ok(bytes) => bytes,
            Err(error) => {
                let code = stdin_code(&error);
                return Ok(ShellStart::Failed(clock.failed(code, error.to_string())));
            }
        };
        if request.mode == super::pty_types::ShellMode::Pty {
            return Ok(super::pty::start_pty(
                self,
                request,
                context,
                cancellation,
                clock,
                command_line,
                stdin,
            ));
        }
        let mut spawned = match self
            .runner
            .spawn(request, self.build_command(request))
            .await
        {
            Ok(spawned) => spawned,
            Err(error) => {
                let reason = format!("could not start `{command_line}`: {error}");
                return Ok(ShellStart::Failed(
                    clock.failed(ShellCode::SpawnFailed, reason),
                ));
            }
        };
        let stdin_task = spawned.child.stdin.take().map(|mut pipe| {
            tokio::spawn(async move {
                let _ = pipe.write_all(&stdin).await;
                let _ = pipe.shutdown().await;
            })
        });
        let (streams, cap) = self.start_readers(context, request, &mut spawned.child);
        let snapshot = (
            Arc::clone(&streams.stdout),
            Arc::clone(&streams.stderr),
            streams.merged.clone(),
        );
        let pidfd = spawned
            .terminator
            .is_local_group()
            .then(|| super::process::ProcessFd::open(spawned.pid))
            .flatten();
        Ok(ShellStart::Started(ShellHandle {
            child: Some(spawned.child),
            pid: spawned.pid,
            pidfd,
            terminator: Some(spawned.terminator),
            stdin_task,
            streams: Some(streams),
            snapshot,
            pty: None,
            terminal: None,
            request: request.clone(),
            limits: self.limits,
            renderer: Arc::clone(&self.renderer),
            context: context.clone(),
            clock,
            command_line,
            cap,
            timeout: self.timeout(request),
            cancellation,
        }))
    }

    pub(super) async fn run(
        &self,
        context: &ToolContext,
        request: &ShellRequest,
    ) -> Result<ToolOutput> {
        if request.detach {
            let clock = Clock::start(self.digest(request)?);
            let command_line = redact(
                &describe_command(&request.shell, &request.script),
                &self.secrets,
            );
            let output = clock.failed(
                ShellCode::InvalidInput,
                "detached execution requires ShellTool::start so the caller owns the ShellHandle",
            );
            return self.report(&output, &command_line);
        }
        let handle = match self.start(request, context, context.cancellation()).await? {
            ShellStart::Failed(output) => {
                let command_line = redact(
                    &describe_command(&request.shell, &request.script),
                    &self.secrets,
                );
                return self.report(&output, &command_line);
            }
            ShellStart::Started(handle) => handle,
        };
        let output = handle.wait().await;
        render(&*self.renderer, &output)
    }

    /// Starts one reader per pipe. Each redacts before it keeps anything, so no
    /// secret can reach the capture, the live stream or the audit record.
    fn start_readers(
        &self,
        context: &ToolContext,
        request: &ShellRequest,
        child: &mut tokio::process::Child,
    ) -> (Streams, usize) {
        let cap = self.output_cap(request);
        let capture = Arc::new(Mutex::new(Captured::new(cap, self.limits.tail_bytes)));
        let errors = Arc::new(Mutex::new(Captured::new(cap, self.limits.tail_bytes)));
        let merged = request
            .merge_stderr
            .then(|| Arc::new(Mutex::new(SharedCapture::new(cap, self.limits.tail_bytes))));
        let merge = request.merge_stderr;

        let stdout_task = tokio::spawn(
            StreamReader::new(
                StreamRole::Stdout,
                context,
                &self.secrets,
                cap,
                merge,
                capture.clone(),
                merged.clone(),
            )
            .run(child.stdout.take()),
        );
        let stderr_task = tokio::spawn(
            StreamReader::new(
                StreamRole::Stderr,
                context,
                &self.secrets,
                cap,
                merge,
                errors.clone(),
                merged.clone(),
            )
            .run(child.stderr.take()),
        );
        let streams = Streams {
            stdout: capture,
            stderr: errors,
            merged,
            stdout_task,
            stderr_task,
        };
        (streams, cap)
    }
}
