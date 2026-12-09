//! Running a command: the process, its readers, its exit and its termination.

use super::waiting::{Detached, Streams, Wait, Waited};
use super::{
    Arc, AsyncWriteExt, Captured, Clock, Decode, Digest, Mutex, Result, SharedCapture, ShellCode,
    ShellOutput, ShellRequest, ShellTool, Spawned, StreamReader, StreamRole, Terminator, Timestamp,
    ToolContext, ToolOutput, append, decode, describe_command, outcome, redact, stdin_code,
    wait_reason,
};

impl ShellTool {
    pub(super) async fn run(
        &self,
        context: &ToolContext,
        request: &ShellRequest,
    ) -> Result<ToolOutput> {
        let clock = Clock::start(self.digest(request)?);
        let command_line = redact(
            &describe_command(&request.shell, &request.script),
            &self.secrets,
        );

        if context.is_cancelled() {
            let output = clock.failed(ShellCode::Cancelled, "cancelled before the process started");
            return self.report(&output, &command_line);
        }

        let stdin = match self.stdin(request).await {
            Ok(bytes) => bytes,
            Err(error) => {
                let code = stdin_code(&error);
                let output = clock.failed(code, error.to_string());
                return self.report(&output, &command_line);
            }
        };

        let mut child = match self
            .runner
            .spawn(request, self.build_command(request))
            .await
        {
            Ok(spawned) => spawned,
            Err(error) => {
                let reason = format!("could not start `{command_line}`: {error}");
                let output = clock.failed(ShellCode::SpawnFailed, reason);
                return self.report(&output, &command_line);
            }
        };

        if let Some(mut pipe) = child.child.stdin.take() {
            tokio::spawn(async move {
                let _ = pipe.write_all(&stdin).await;
                let _ = pipe.shutdown().await;
            });
        }

        self.execute(context, request, child, &clock, &command_line)
            .await
    }

    async fn execute(
        &self,
        context: &ToolContext,
        request: &ShellRequest,
        mut spawned: Spawned,
        clock: &Clock,
        command_line: &str,
    ) -> Result<ToolOutput> {
        let child = &mut spawned.child;
        let pid = spawned.pid;
        let mut terminator = spawned.terminator;
        let (streams, cap) = self.start_readers(context, request, child);
        // Kept beside `streams` for the detached path, which reads what has
        // arrived without waiting for the readers to finish.
        let snapshot = (Arc::clone(&streams.stdout), Arc::clone(&streams.stderr));

        // A request may ask to be left alone before it is even waited for. It is
        // the same path as a detach from outside — the process is handed on
        // either way — so the only difference is that nobody had to ask twice.
        let waited = if request.detach {
            Waited {
                status: Err(std::io::Error::other("the process was not waited for")),
                how: Wait::Detached,
            }
        } else {
            self.wait_for_exit(context, request, child, &mut terminator)
                .await
        };
        let status = waited.status;
        let how = waited.how;
        let detached = matches!(how, Wait::Detached);

        // A detached call reports what has arrived so far and returns without
        // draining: the readers belong to a process that is still running, and
        // waiting for them would defeat the point of detaching.
        //
        // The `Child` and the readers have to outlive this function for that to
        // be true. `kill_on_drop` is set on the command, so letting the `Child`
        // fall out of scope would kill the very process the caller just asked to
        // leave alone. A task holds them instead, and ends when the process does.
        if detached {
            // The terminator is not disarmed here: it is handed to the task
            // that holds the process, which ends the group when the host does.
            // What is left of the bound, not a fresh one: the request's timeout
            // is the whole call's, and a process that is handed on halfway
            // through it does not get to start over.
            let deadline = self
                .timeout(request)
                .map(|bound| bound.saturating_sub(clock.started.elapsed()));
            let detector = Detached {
                child: spawned.child,
                stdout_task: streams.stdout_task,
                stderr_task: streams.stderr_task,
                deadline,
                cancellation: context.cancellation(),
                grace: self.limits.grace,
                terminator,
            };
            tokio::spawn(detector.hold());
            return self.detached_output(request, &snapshot, cap, clock, command_line);
        }

        let drained = streams
            .drain(
                self.limits.drain,
                context,
                request.merge_stderr,
                pid,
                child,
                &mut terminator,
            )
            .await;

        let read_error = drained
            .stdout
            .error
            .clone()
            .or_else(|| drained.stderr.error.clone());
        let (code, exit_code, signal) = outcome(&status, how, read_error.is_some());
        let mut reason = wait_reason(&status);
        if let Some(error) = read_error {
            reason = Some(append(
                reason,
                &format!("reading the output failed: {error}"),
            ));
        }
        if !drained.complete {
            reason = Some(append(
                reason,
                "the output pipes were still open after the drain deadline; output may be incomplete",
            ));
        }

        let decoded = decode(&Decode {
            request,
            stdout: &drained.stdout,
            stderr: &drained.stderr,
            merged: drained.merged.as_ref(),
            cap,
            budget: self.limits.max_model_bytes,
        });
        let mut output_hash = decoded.stdout.as_bytes().to_vec();
        output_hash.extend_from_slice(decoded.stderr.as_bytes());

        let output = ShellOutput {
            code,
            exit_code,
            signal,
            stdout: decoded.stdout,
            stderr: decoded.stderr,
            duration_ms: clock.elapsed_ms(),
            bytes_read: decoded.bytes_read,
            truncated: decoded.truncated,
            cwd: request.cwd.clone(),
            summary: decoded.summary,
            reason,
            request_digest: clock.digest,
            output_hash: Digest::of(&output_hash),
            started_at: clock.started_at,
            ended_at: Timestamp::now(),
        };
        self.report(&output, command_line)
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
