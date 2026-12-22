//! How a call stops waiting and drains its stream readers.

use super::process::ProcessFd;
use super::{
    Arc, Captured, Duration, ExitStatus, Mutex, SharedCapture, Signal, Terminator, ToolContext,
    kill_group, lock_or_recover, redact::close_abandoned, with_timeout,
};

/// How the process ended: its status, and how the executor stopped waiting.
///
/// The two ways the executor can stop a process are not the same answer as the
/// process ending on its own, so they are a value of their own rather than
/// flags beside a status.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Wait {
    /// The process was waited for.
    #[default]
    Exited,
    /// The request's time bound was reached and the group was killed.
    TimedOut,
    /// The host cancelled the call and the group was killed.
    Cancelled,
}

/// What a wait found: the process's own status, and how it stopped.
pub(super) struct Waited {
    pub(super) status: std::io::Result<ExitStatus>,
    pub(super) how: Wait,
}

/// The two readers of one invocation, and where they file what they read.
pub(super) struct Streams {
    pub(super) stdout: Arc<Mutex<Captured>>,
    pub(super) stderr: Arc<Mutex<Captured>>,
    pub(super) merged: Option<Arc<Mutex<SharedCapture>>>,
    pub(super) stdout_task: tokio::task::JoinHandle<()>,
    pub(super) stderr_task: tokio::task::JoinHandle<()>,
}

/// What the readers left behind.
pub(super) struct Drained {
    pub(super) stdout: Captured,
    pub(super) stderr: Captured,
    pub(super) merged: Option<SharedCapture>,
    /// Whether both readers ended on their own before the deadline.
    pub(super) complete: bool,
}

impl Streams {
    /// Waits for the readers, but not forever: a process that hands its pipes
    /// to a child and exits would otherwise stall the call for as long as that
    /// child lives. Borrows `self` so dropping an in-flight wait leaves the
    /// reader handles owned by [`super::handle::ShellHandle::drop`].
    #[allow(
        clippy::too_many_arguments,
        reason = "internal drain helper keeps explicit ownership parameters without a wrapper struct"
    )]
    pub(super) async fn drain(
        &mut self,
        deadline: Duration,
        context: &ToolContext,
        merge: bool,
        pid: Option<u32>,
        pidfd: Option<&ProcessFd>,
        how: Wait,
        child: &mut tokio::process::Child,
        terminator: &mut Box<dyn Terminator>,
    ) -> Drained {
        let mut out_done = false;
        let mut err_done = false;
        let complete = {
            let stdout_task = &mut self.stdout_task;
            let stderr_task = &mut self.stderr_task;
            with_timeout(deadline, async {
                tokio::join!(
                    async {
                        let _ = stdout_task.await;
                        out_done = true;
                    },
                    async {
                        let _ = stderr_task.await;
                        err_done = true;
                    },
                );
            })
            .await
            .is_ok()
        };

        if !complete {
            // Only signals if `child` is still unreaped (never reuses a freed PGID).
            kill_group(pid, pidfd, Signal::Kill, child);
            if !out_done {
                self.stdout_task.abort();
            }
            if !err_done {
                self.stderr_task.abort();
            }
            let join_bound = deadline.min(Duration::from_millis(200));
            let stdout_task = &mut self.stdout_task;
            let stderr_task = &mut self.stderr_task;
            let _ = with_timeout(join_bound, async {
                if !out_done {
                    let _ = stdout_task.await;
                }
                if !err_done {
                    let _ = stderr_task.await;
                }
            })
            .await;
            close_abandoned(context, merge, &self.stdout, &self.stderr);
        } else if matches!(how, Wait::Exited) {
            // On Linux with `pidfd`, the leader is still an unreaped zombie here,
            // so signalling its PGID kills surviving descendants with zero reuse
            // risk. On platforms without `pidfd`, `child.id()` is already `None`
            // and `kill_group` is a safe no-op.
            kill_group(pid, pidfd, Signal::Kill, child);
        }
        terminator.disarm();

        Drained {
            stdout: lock_or_recover(&self.stdout).clone(),
            stderr: lock_or_recover(&self.stderr).clone(),
            merged: self
                .merged
                .as_ref()
                .map(|shared| lock_or_recover(shared).clone()),
            complete,
        }
    }
}

/// Awaits exit of `child`, timeout, or `cancellation` without reaping the
/// leader on Linux `pidfd` targets so subsequent group cleanup and stream
/// draining never race against PID/PGID reuse.
pub(super) async fn wait_owned(
    child: &mut tokio::process::Child,
    pid: Option<u32>,
    pidfd: Option<&ProcessFd>,
    terminator: &mut Box<dyn Terminator>,
    deadline: Option<Duration>,
    grace: Duration,
    cancellation: &super::Cancellation,
) -> Waited {
    let bounded = async move {
        match deadline {
            Some(bound) => tokio::time::sleep(bound).await,
            None => std::future::pending::<()>().await,
        }
    };
    #[cfg(target_os = "linux")]
    if terminator.is_local_group() {
        if let Some(fd) = pidfd {
            let how = tokio::select! {
                exited = fd.wait_exit_unreaped() => {
                    if exited {
                        return Waited {
                            // Reaped strictly after `Streams::drain`.
                            status: Err(std::io::Error::other("pending leader reap")),
                            how: Wait::Exited,
                        };
                    }
                    return Waited {
                        status: child.wait().await,
                        how: Wait::Exited,
                    };
                }
                () = bounded => {
                    kill_group(pid, Some(fd), Signal::Terminate, child);
                    let _ = with_timeout(grace, fd.wait_exit_unreaped()).await;
                    kill_group(pid, Some(fd), Signal::Kill, child);
                    Wait::TimedOut
                }
                () = cancellation.cancelled() => {
                    kill_group(pid, Some(fd), Signal::Terminate, child);
                    let _ = with_timeout(grace, fd.wait_exit_unreaped()).await;
                    kill_group(pid, Some(fd), Signal::Kill, child);
                    Wait::Cancelled
                }
            };
            return Waited {
                // Reaped strictly after `Streams::drain` so PID/PGID stay pinned.
                status: Err(std::io::Error::other("pending leader reap")),
                how,
            };
        }
    }
    let _ = (pid, pidfd);
    let (status, how) = tokio::select! {
        status = child.wait() => (status, Wait::Exited),
        () = bounded => (terminator.terminate(child, grace).await, Wait::TimedOut),
        () = cancellation.cancelled() => (terminator.terminate(child, grace).await, Wait::Cancelled),
    };
    Waited { status, how }
}
