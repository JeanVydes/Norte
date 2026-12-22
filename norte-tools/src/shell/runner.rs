//! Where a command runs, as a trait a host can replace.
//!
//! [`crate::ShellTool`] owns the policy of a call: the time bound,
//! the output caps, the redaction, the audit record and the shape of the result.
//! What it does not own is *where* the process runs. A [`CommandRunner`] does
//! that, and a host that needs its commands in a sandbox, over SSH, or inside a
//! container implements the trait and hands it to
//! [`ShellTool::with_runner`](crate::ShellTool::with_runner).
//!
//! [`LocalRunner`] is the default: a process on this host, in its own process
//! group, killed when the call is.

use std::process::Stdio;

use async_trait::async_trait;
use tokio::process::Command;

use norte_core::Result;

use crate::shell::ShellRequest;
#[cfg(unix)]
use crate::shell::{Signal, kill_group};

/// A process a runner started, and the handles the tool needs to finish it.
pub struct Spawned {
    /// The running process.
    pub child: tokio::process::Child,
    /// The process id, when the runner reports one.
    pub pid: Option<u32>,
    /// How to end the process. The local runner ends a whole process group;
    /// a remote one stops whatever it started.
    pub terminator: Box<dyn Terminator>,
}

impl std::fmt::Debug for Spawned {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Spawned")
            .field("pid", &self.pid)
            .finish_non_exhaustive()
    }
}

/// Ends a process a runner started.
#[async_trait]
pub trait Terminator: Send {
    /// Asks the process to stop and gives it `grace` to leave, then kills it.
    /// Returns its status, or the error of a wait that failed.
    async fn terminate(
        &mut self,
        child: &mut tokio::process::Child,
        grace: std::time::Duration,
    ) -> std::io::Result<std::process::ExitStatus>;

    /// Lets the process outlive the call: nothing is killed when this is
    /// dropped.
    fn disarm(&mut self);

    /// Reports whether this terminator operates on a local process group whose
    /// leader identity can be pinned without reaping (e.g. Linux `pidfd`).
    #[doc(hidden)]
    fn is_local_group(&self) -> bool {
        false
    }
}

/// Starts a command and ends it.
///
/// The tool builds the [`Command`] (interpreter, script, environment, working
/// directory) and the runner decides what to do with it. A runner that does not
/// run a local process ignores the command and builds its own from the
/// [`ShellRequest`].
#[async_trait]
pub trait CommandRunner: Send + Sync {
    /// Starts `request`, given the command the local policy built for it.
    ///
    /// # Errors
    ///
    /// Returns an error when the process cannot be started.
    async fn spawn(&self, request: &ShellRequest, command: Command) -> Result<Spawned>;
}

/// The default runner: a process on this host, in its own process group.
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalRunner;

#[async_trait]
impl CommandRunner for LocalRunner {
    async fn spawn(&self, _request: &ShellRequest, mut command: Command) -> Result<Spawned> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command.kill_on_drop(true);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.as_std_mut().process_group(0);
        }
        let child = command.spawn().map_err(|error| {
            norte_core::Error::InvalidInput(format!("could not start: {error}"))
        })?;
        let pid = child.id();
        Ok(Spawned {
            child,
            pid,
            terminator: Box::new(GroupTerminator::new(pid)),
        })
    }
}

/// Ends a process group: the polite signal first, the kill after the grace.
#[cfg(unix)]
#[derive(Debug)]
pub struct GroupTerminator {
    group: Option<nix::unistd::Pid>,
    pidfd: Option<crate::shell::process::ProcessFd>,
}

#[cfg(unix)]
impl GroupTerminator {
    /// A terminator for the group of `pid`.
    #[must_use]
    pub fn new(pid: Option<u32>) -> Self {
        Self {
            group: pid
                .and_then(|pid| i32::try_from(pid).ok())
                .map(nix::unistd::Pid::from_raw),
            pidfd: crate::shell::process::ProcessFd::open(pid),
        }
    }
}

#[cfg(unix)]
#[async_trait]
impl Terminator for GroupTerminator {
    async fn terminate(
        &mut self,
        child: &mut tokio::process::Child,
        grace: std::time::Duration,
    ) -> std::io::Result<std::process::ExitStatus> {
        // Never signal a historical PGID once the leader has already been reaped.
        if child.id().is_none() {
            self.disarm();
            return child.wait().await;
        }
        let Some(pid) = self.group else {
            return child.wait().await;
        };
        let raw = u32::try_from(pid.as_raw()).ok();
        kill_group(raw, self.pidfd.as_ref(), Signal::Terminate, child);
        #[cfg(target_os = "linux")]
        if let Some(fd) = self.pidfd.as_ref() {
            let _ = tokio::time::timeout(grace, fd.wait_exit_unreaped()).await;
            // Leader is still unreaped here, so its PGID cannot be reused.
            kill_group(raw, self.pidfd.as_ref(), Signal::Kill, child);
            self.disarm();
            return crate::shell::process::reap_child(child, grace).await;
        }
        if let Ok(status) = tokio::time::timeout(grace, child.wait()).await {
            // Leader is already reaped; never signal a historical PGID afterward.
            self.disarm();
            return status;
        }
        kill_group(raw, self.pidfd.as_ref(), Signal::Kill, child);
        self.disarm();
        crate::shell::process::reap_child(child, grace).await
    }

    fn disarm(&mut self) {
        self.group = None;
        self.pidfd = None;
    }

    fn is_local_group(&self) -> bool {
        true
    }
}

/// Ends a process that has no group of its own.
#[cfg(not(unix))]
#[derive(Debug)]
pub struct GroupTerminator;

#[cfg(not(unix))]
impl GroupTerminator {
    /// A terminator for the process of `pid`, which this platform does not
    /// group.
    #[must_use]
    pub fn new(_pid: Option<u32>) -> Self {
        Self
    }
}

#[cfg(not(unix))]
#[async_trait]
impl Terminator for GroupTerminator {
    async fn terminate(
        &mut self,
        child: &mut tokio::process::Child,
        grace: std::time::Duration,
    ) -> std::io::Result<std::process::ExitStatus> {
        if let Ok(status) = tokio::time::timeout(grace, child.kill()).await {
            status?;
        }
        child.wait().await
    }

    fn disarm(&mut self) {}
}
