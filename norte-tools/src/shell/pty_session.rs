//! Best-effort pure-safe POSIX session cleanup for interactive PTY job control
//! (`C8.1-R02`): interactive shells may place children in separate process groups
//! inside the same session `SID == leader_pid`.

/// Sends `SIGKILL` to every process belonging to POSIX session `sid` (skipping
/// our own PID). Called while the PTY session leader is still unreaped so the
/// kernel guarantees `sid` cannot have been reused.
#[cfg(target_os = "linux")]
pub(super) fn kill_session_members(sid: u32) {
    let self_pid = std::process::id();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return;
    };
    let Ok(target_sid) = i32::try_from(sid) else {
        return;
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Ok(pid) = name.parse::<u32>() else {
            continue;
        };
        if pid == self_pid || pid == 0 {
            continue;
        }
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        if proc_session_id(&stat) == Some(target_sid) {
            if let Ok(raw) = i32::try_from(pid) {
                let _ = nix::sys::signal::kill(
                    nix::unistd::Pid::from_raw(raw),
                    nix::sys::signal::Signal::SIGKILL,
                );
            }
        }
    }
}

/// Parses field 6 (`session`) from `/proc/<pid>/stat`, safely skipping any
/// parentheses or spaces inside the `comm` field (field 2).
#[cfg(target_os = "linux")]
fn proc_session_id(stat: &str) -> Option<i32> {
    let (_, after_comm) = stat.rsplit_once(')')?;
    // Fields after `)`: 3=state, 4=ppid, 5=pgrp, 6=session.
    after_comm.split_whitespace().nth(3)?.parse::<i32>().ok()
}

#[cfg(not(target_os = "linux"))]
pub(super) fn kill_session_members(_sid: u32) {
    // Non-Linux Unix relies on GroupTerminator + PTY master close (SIGHUP).
}
