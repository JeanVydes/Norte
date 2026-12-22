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
    /// child lives. Past the deadline the group is killed and whatever arrived
    /// is taken.
    pub(super) async fn drain(
        self,
        deadline: Duration,
        context: &ToolContext,
        merge: bool,
        pid: Option<u32>,
        child: &mut tokio::process::Child,
        terminator: &mut Box<dyn Terminator>,
    ) -> Drained {
        let stdout_abort = self.stdout_task.abort_handle();
        let stderr_abort = self.stderr_task.abort_handle();
        let complete = with_timeout(deadline, async {
            let _ = self.stdout_task.await;
            let _ = self.stderr_task.await;
        })
        .await
        .is_ok();

        if !complete {
            kill_group(pid, Signal::Kill, child);
            stdout_abort.abort();
            stderr_abort.abort();
            close_abandoned(context, merge, &self.stdout, &self.stderr);
        }
        terminator.disarm();

        Drained {
            stdout: lock_or_recover(&self.stdout).clone(),
            stderr: lock_or_recover(&self.stderr).clone(),
            merged: self.merged.map(|shared| lock_or_recover(&shared).clone()),
            complete,
        }
    }
}
