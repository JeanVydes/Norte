//! The host's bounds for one invocation: run time, output size and drain.

use std::time::Duration;

use super::pty_types::PtyLimits;

/// The host's bounds for every invocation: the executor's answers to "how long
/// may this run", "how much may it write" and "how long do I wait for the pipes
/// once it is gone".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShellLimits {
    /// Used when the request does not ask for a time bound.
    pub default_timeout: Duration,
    /// Ceiling for a request's `timeout_ms`.
    pub max_timeout: Duration,
    /// Whether a request of `0` is granted, meaning no bound at all.
    ///
    /// On by default. A call with no bound cannot be told from a hung one by
    /// whoever is waiting, so a host that needs that distinction turns this off
    /// and every zero gets the host's default bound. The process stays the
    /// host's to kill: the group guard, the cancellation token and the detach
    /// token reach it exactly as they do a bounded call.
    pub allow_indefinite: bool,
    /// How long a signalled process group has to leave before it is killed.
    pub grace: Duration,
    /// How long to wait for the output pipes once the process has been reaped.
    /// A process that leaves a child holding them cannot stall the call.
    pub drain: Duration,
    /// Bytes kept per stream, and the ceiling for a request's
    /// `max_output_bytes`.
    pub max_output_bytes: usize,
    /// Bytes of each stream (and of the summary) that reach the model; what is
    /// left out is elided around both ends with a marker.
    pub max_model_bytes: usize,
    /// Bytes of the *last* output kept for the summary's tail, whatever
    /// [`Self::max_output_bytes`] kept at the front.
    pub tail_bytes: usize,
    /// Host bounds for interactive PTY sessions (disabled by default).
    pub pty: PtyLimits,
}

impl Default for ShellLimits {
    fn default() -> Self {
        Self {
            default_timeout: Duration::from_secs(120),
            max_timeout: Duration::from_secs(600),
            allow_indefinite: true,
            grace: Duration::from_secs(2),
            drain: Duration::from_secs(2),
            max_output_bytes: 1024 * 1024,
            max_model_bytes: 32 * 1024,
            tail_bytes: 64 * 1024,
            pty: PtyLimits::default(),
        }
    }
}
