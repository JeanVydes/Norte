//! Safe process-group identity and signalling helpers.
//!
//! # Identity & platform guarantees
//! - Never signals a PID or PGID once the owning [`tokio::process::Child`] has
//!   been reaped (`child.id().is_none()`).
//! - Never scans `/proc` inside async executors or `Drop`.
//! - On **Linux 5.3+**, opens a `pidfd` while the newly spawned leader is
//!   unreaped and awaits exit via `rustix::event::poll` (non-reaping). Because the
//!   leader stays a zombie until [`reap_child`] runs, the kernel guarantees its
//!   PID and PGID cannot be reused while `killpg` targets the process group.
//!   If `killpg` fails, `pidfd_send_signal` targets the pinned leader directly.
//! - On **non-Linux Unix** (or Linux kernels without `pidfd_open`), `SIGTERM`
//!   and `SIGKILL` are sent only while the leader is unreaped; once
//!   `child.wait()` returns, no further signals are issued to historical IDs.
//! - On **non-Unix targets**, signalling delegates to `child.start_kill()`.
//! - **Not a sandbox**: descendants that deliberately move into another
//!   session/process group (e.g. `setsid()`) are outside group ownership.

use std::process::ExitStatus;
use std::time::Duration;

/// Signals sent to an unreaped process group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Signal {
    #[cfg(unix)]
    Terminate,
    Kill,
}

/// Owned handle to a Linux `pidfd` pinning the exact leader process identity.
#[cfg(target_os = "linux")]
#[derive(Debug)]
pub(super) struct ProcessFd(std::os::fd::OwnedFd);

#[cfg(not(target_os = "linux"))]
#[derive(Debug)]
pub(super) struct ProcessFd;

#[cfg(target_os = "linux")]
impl ProcessFd {
    /// Opens a non-blocking `pidfd` for an unreaped `pid`, returning `None` if
    /// unavailable (e.g. older kernel or invalid PID).
    pub(super) fn open(pid: Option<u32>) -> Option<Self> {
        let raw = pid.and_then(|value| i32::try_from(value).ok())?;
        let typed = rustix::process::Pid::from_raw(raw)?;
        rustix::process::pidfd_open(typed, rustix::process::PidfdFlags::NONBLOCK)
            .ok()
            .map(Self)
    }

    /// Waits asynchronously for the pinned leader process to exit **without
    /// reaping it**, keeping its PID and PGID reserved by the kernel.
    /// Uses `rustix::event::poll` with a `CLOEXEC` wakeup pipe so dropping the
    /// future wakes and releases the blocking waiter immediately (zero busy
    /// loop, zero `unsafe`, zero deprecated `AsyncFd` APIs).
    /// Returns `false` if waiting via `pidfd` is not possible.
    pub(super) async fn wait_exit_unreaped(&self) -> bool {
        use rustix::event::{PollFd, PollFlags, poll};
        use rustix::pipe::{PipeFlags, pipe_with};
        use std::os::fd::AsFd;

        let Ok(dup) = self.0.as_fd().try_clone_to_owned() else {
            return false;
        };
        let Ok((wake_rx, wake_tx)) = pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK) else {
            return false;
        };
        // Closing `wake_tx` on future drop triggers POLLHUP on `wake_rx`, waking `poll()` immediately.
        let _wake_guard = wake_tx;
        let result = tokio::task::spawn_blocking(move || {
            loop {
                let mut fds = [
                    PollFd::new(&dup, PollFlags::IN),
                    PollFd::new(&wake_rx, PollFlags::IN),
                ];
                match poll(&mut fds, None) {
                    Ok(_) => {
                        let pid_revents = fds.first().map_or(PollFlags::empty(), PollFd::revents);
                        let wake_revents = fds.get(1).map_or(PollFlags::empty(), PollFd::revents);
                        if pid_revents.intersects(PollFlags::IN | PollFlags::HUP | PollFlags::ERR) {
                            return true;
                        }
                        if wake_revents.intersects(PollFlags::IN | PollFlags::HUP | PollFlags::ERR)
                        {
                            return false;
                        }
                    }
                    Err(rustix::io::Errno::INTR) => {}
                    Err(_) => return false,
                }
            }
        })
        .await;
        matches!(result, Ok(true))
    }

    fn send_signal(&self, signal: Signal) -> bool {
        let native = match signal {
            Signal::Terminate => rustix::process::Signal::TERM,
            Signal::Kill => rustix::process::Signal::KILL,
        };
        rustix::process::pidfd_send_signal(&self.0, native).is_ok()
    }
}

#[cfg(not(target_os = "linux"))]
impl ProcessFd {
    pub(super) fn open(_pid: Option<u32>) -> Option<Self> {
        None
    }
}

/// Signals the process group **only while `child` is still unreaped**.
///
/// Checking `child.id().is_none()` prevents signalling a released PID/PGID
/// after `child.wait()` has returned.
pub(super) fn kill_group(
    pid: Option<u32>,
    pidfd: Option<&ProcessFd>,
    signal: Signal,
    child: &mut tokio::process::Child,
) {
    if child.id().is_none() {
        return;
    }
    #[cfg(unix)]
    {
        let native = match signal {
            Signal::Terminate => nix::sys::signal::Signal::SIGTERM,
            Signal::Kill => nix::sys::signal::Signal::SIGKILL,
        };
        if let Some(raw) = pid.and_then(|value| i32::try_from(value).ok()) {
            let group = nix::unistd::Pid::from_raw(raw);
            if nix::sys::signal::killpg(group, native).is_ok() {
                return;
            }
        }
        #[cfg(target_os = "linux")]
        if let Some(fd) = pidfd {
            if fd.send_signal(signal) {
                return;
            }
        }
        #[cfg(not(target_os = "linux"))]
        let _ = pidfd;
    }
    #[cfg(not(unix))]
    let _ = (pid, pidfd, signal);
    let _ = child.start_kill();
}

/// Reaps `child` with a bounded grace wait. Calling this releases the OS PID
/// and PGID; callers must never signal the group afterward.
pub(super) async fn reap_child(
    child: &mut tokio::process::Child,
    grace: Duration,
) -> std::io::Result<ExitStatus> {
    tokio::time::timeout(grace, child.wait())
        .await
        .unwrap_or_else(|_| {
            Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "the process did not exit within the reap bound",
            ))
        })
}
