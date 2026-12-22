//! Running a command: the process, its readers, its exit and its termination.

use super::handle::{ShellHandle, ShellStart};
use super::waiting::{Detached, Streams, Wait, Waited};
use super::{
    Arc, AsyncWriteExt, Captured, Clock, Mutex, Result, SharedCapture, ShellCode, ShellOutput,
    ShellRequest, ShellTool, StreamReader, StreamRole, Terminator, ToolContext, ToolOutput,
    describe_command, redact, stdin_code,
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
        let snapshot = (Arc::clone(&streams.stdout), Arc::clone(&streams.stderr));
        Ok(ShellStart::Started(ShellHandle {
            child: Some(spawned.child),
            pid: spawned.pid,
            terminator: Some(spawned.terminator),
            stdin_task,
            streams: Some(streams),
            snapshot,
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
        let mut handle = match self.start(request, context, context.cancellation()).await? {
            ShellStart::Failed(output) => {
                let command_line = redact(
                    &describe_command(&request.shell, &request.script),
                    &self.secrets,
                );
                return self.report(&output, &command_line);
            }
            ShellStart::Started(handle) => handle,
        };
        if request.detach {
            let output = handle.detached_output();
            let rendered = handle.render_output(&output)?;
            detach_legacy(handle);
            return Ok(rendered);
        }
        let child = handle.child.take();
        let terminator = handle.terminator.take();
        let (Some(mut child), Some(mut terminator)) = (child, terminator) else {
            return handle.render_output(&ShellOutput::failed(
                ShellCode::IoError,
                "process handle was already consumed",
                handle.clock.started.elapsed(),
                handle.clock.digest,
                handle.clock.started_at,
            ));
        };
        let waited = self
            .wait_for_exit(context, request, &mut child, &mut terminator)
            .await;
        if matches!(waited.how, Wait::Detached) {
            handle.child = Some(child);
            handle.terminator = Some(terminator);
            let output = handle.detached_output();
            let rendered = handle.render_output(&output)?;
            detach_legacy(handle);
            return Ok(rendered);
        }
        if let Some(stdin_task) = handle.stdin_task.take() {
            let abort = stdin_task.abort_handle();
            if tokio::time::timeout(self.limits.drain, stdin_task)
                .await
                .is_err()
            {
                abort.abort();
            }
        }
        let Some(streams) = handle.streams.take() else {
            return handle.render_output(&ShellOutput::failed(
                ShellCode::IoError,
                "process streams were already consumed",
                handle.clock.started.elapsed(),
                handle.clock.digest,
                handle.clock.started_at,
            ));
        };
        let drained = streams
            .drain(
                self.limits.drain,
                context,
                request.merge_stderr,
                handle.pid,
                &mut child,
                &mut terminator,
            )
            .await;
        let output = super::results::finish_output(&handle, &waited, &drained);
        handle.render_output(&output)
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

    /// Waits for the process to end, or for one of the three things that can end
    /// the wait for it.
    ///
    /// The three are not the same. Cancelling and timing out kill the group;
    /// detaching does not — it stops waiting and leaves the process running, so
    /// whoever detached it reads the rest later.
    ///
    /// A call the host allowed no bound has no deadline to reach: the timeout
    /// branch never completes, and the call ends the way every other one can —
    /// the process exits, the caller cancels, or the caller detaches.
    async fn wait_for_exit(
        &self,
        context: &ToolContext,
        request: &ShellRequest,
        child: &mut tokio::process::Child,
        terminator: &mut Box<dyn Terminator>,
    ) -> Waited {
        let deadline = self.timeout(request);
        let bounded = async move {
            match deadline {
                Some(bound) => tokio::time::sleep(bound).await,
                None => std::future::pending::<()>().await,
            }
        };
        let grace = self.limits.grace;

        let (status, how) = tokio::select! {
            status = child.wait() => (status, Wait::Exited),
            () = bounded => (terminator.terminate(child, grace).await, Wait::TimedOut),
            () = context.cancelled() => (terminator.terminate(child, grace).await, Wait::Cancelled),
            // The terminator is disarmed by the caller, where the process is
            // handed on: a request that asked to be detached before the wait
            // never reaches this branch and needs the same thing done.
            () = context.detached() => (
                Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "detached",
                )),
                Wait::Detached,
            ),
        };
        Waited { status, how }
    }
}

fn detach_legacy(mut handle: ShellHandle) {
    let (Some(child), Some(terminator), Some(streams)) = (
        handle.child.take(),
        handle.terminator.take(),
        handle.streams.take(),
    ) else {
        return;
    };
    let deadline = handle
        .timeout
        .map(|bound| bound.saturating_sub(handle.clock.started.elapsed()));
    let detector = Detached {
        child,
        stdout_task: streams.stdout_task,
        stderr_task: streams.stderr_task,
        deadline,
        cancellation: handle.cancellation.clone(),
        grace: handle.limits.grace,
        terminator,
    };
    tokio::spawn(detector.hold());
}
