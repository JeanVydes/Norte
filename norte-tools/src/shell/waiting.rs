//! How a call stops waiting and drains its stream readers.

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
            kill_group(pid, Signal::Kill, child);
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
            // Leader exited and pipes reached EOF, yet descendants with
            // redirected stdio may still be running in the process group.
            // Signal the group before disarming (subject to the standard
            // POSIX PGID-reuse caveat after wait).
            kill_group(pid, Signal::Kill, child);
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

pub(super) async fn wait_owned(
    child: &mut tokio::process::Child,
    terminator: &mut Box<dyn Terminator>,
    deadline: Option<Duration>,
    grace: Duration,
    cancellation: &super::Cancellation,
    pty_session: Option<u32>,
) -> Waited {
    let bounded = async move {
        match deadline {
            Some(bound) => tokio::time::sleep(bound).await,
            None => std::future::pending::<()>().await,
        }
    };
    let (status, how) = tokio::select! {
        status = child.wait() => (status, Wait::Exited),
        () = bounded => {
            if let Some(sid) = pty_session {
                super::pty_session::kill_session_members(sid);
            }
            (terminator.terminate(child, grace).await, Wait::TimedOut)
        }
        () = cancellation.cancelled() => {
            if let Some(sid) = pty_session {
                super::pty_session::kill_session_members(sid);
            }
            (terminator.terminate(child, grace).await, Wait::Cancelled)
        }
    };
    Waited { status, how }
}
