//! How a call stops waiting: a bounded wait, a detached hand-off and the
//! streams that outlive it.

use super::{
    Arc, Cancellation, Captured, Duration, ExitStatus, Mutex, SharedCapture, Signal, Terminator,
    ToolContext, kill_group, lock_or_recover, redact::close_abandoned, with_timeout,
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
    /// The process was handed on, still running.
    Detached,
}

/// What a wait found: the process's own status, and how it stopped.
pub(super) struct Waited {
    pub(super) status: std::io::Result<ExitStatus>,
    pub(super) how: Wait,
}

/// What a detached call hands to a task, so the process is not killed by the
/// `Child` being dropped.
///
/// `kill_on_drop` is what makes an ordinary call safe: a dropped future leaves
/// no process behind. Detaching asks for the opposite, and the only way to have
/// both is to give the `Child` an owner that outlives the call.
pub(super) struct Detached {
    pub(super) child: tokio::process::Child,
    pub(super) stdout_task: tokio::task::JoinHandle<()>,
    pub(super) stderr_task: tokio::task::JoinHandle<()>,
    /// How long the process may still run. `None` is the host's "no bound".
    pub(super) deadline: Option<Duration>,
    /// What ends the process sooner: the host cancelling the call that owned it.
    pub(super) cancellation: Cancellation,
    /// How long the process has to leave once it has been signalled.
    pub(super) grace: Duration,
    /// How to end it, from the runner that started it.
    pub(super) terminator: Box<dyn Terminator>,
}

impl Detached {
    /// Holds the process until it ends, or until the host ends it.
    ///
    /// Nothing reports a result: the call that would have has already answered.
    /// What this task is for is the two things the call can no longer do — keep
    /// the process alive, and stop it. Handing a process on is not losing it:
    /// the bound the request asked for still applies, and the cancellation token
    /// the host holds still ends the group, which is what `manage_jobs stop`
    /// signals. A process nothing could reach would be a job whose stop button
    /// lied.
    pub(super) async fn hold(mut self) {
        // A process that finished before the call let go of it needs nothing:
        // `try_wait` reaps it instead of waiting for a signal that will never
        // come.
        let already_ended = self.child.try_wait().is_ok_and(|status| status.is_some());
        if !already_ended {
            match hold_until(&mut self.child, self.deadline, &self.cancellation).await {
                Hold::Exited => {}
                Hold::Ended => {
                    let _ = self.terminator.terminate(&mut self.child, self.grace).await;
                }
            }
        }
        // The readers end when the pipes close, which is the process going.
        let _ = self.stdout_task.await;
        let _ = self.stderr_task.await;
    }
}

/// Why a held process stopped being held.
pub(super) enum Hold {
    /// It ended on its own.
    Exited,
    /// The host ended it: its bound was reached, or the call was cancelled.
    Ended,
}

/// Waits for a process nobody is waiting for, until the host says stop.
async fn hold_until(
    child: &mut tokio::process::Child,
    deadline: Option<Duration>,
    cancellation: &Cancellation,
) -> Hold {
    let bounded = async move {
        match deadline {
            Some(bound) => tokio::time::sleep(bound).await,
            None => std::future::pending::<()>().await,
        }
    };
    tokio::select! {
        _ = child.wait() => Hold::Exited,
        () = bounded => Hold::Ended,
        () = cancellation.cancelled() => Hold::Ended,
    }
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
