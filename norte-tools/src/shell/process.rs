//! The process group: the signal, the kill and the guard that keeps a detached group alive.

/// The signals the executor sends to a process group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Signal {
    #[cfg(unix)]
    Terminate,
    Kill,
}

/// Signals the whole group, so children the command left behind go with it; a
/// group that is already gone, or a platform without groups, falls back to the
/// process itself.
pub(super) fn kill_group(pid: Option<u32>, signal: Signal, child: &mut tokio::process::Child) {
    #[cfg(unix)]
    {
        let native = match signal {
            Signal::Terminate => nix::sys::signal::Signal::SIGTERM,
            Signal::Kill => nix::sys::signal::Signal::SIGKILL,
        };
        if let Some(raw) = pid.and_then(|pid| i32::try_from(pid).ok()) {
            let group = nix::unistd::Pid::from_raw(raw);
            if nix::sys::signal::killpg(group, native).is_ok() {
                return;
            }
        }
    }
    #[cfg(not(unix))]
    let _ = (pid, signal);
    let _ = child.start_kill();
}
