//! Live redacted output snapshots for a running [`super::ShellHandle`].

use std::sync::{Arc, Mutex};

use norte_core::sync::lock_or_recover;

use super::{
    Captured, Clock, Decode, Decoded, SharedCapture, ShellHandle, ShellLimits, ShellOutput,
    ShellRequest, decode,
};

/// Result of attempting to start a shell process via [`super::ShellTool::start`].
#[allow(
    clippy::large_enum_variant,
    reason = "start returns either the owned handle or the complete failed ShellOutput without extra boxing"
)]
pub enum ShellStart {
    /// The process and its supervised helper tasks started and belong to this handle.
    Started(ShellHandle),
    /// The process could not start (cancelled before spawn, bad stdin, disabled, or spawn error).
    Failed(ShellOutput),
}

pub(super) type SnapshotSources = (
    Arc<Mutex<Captured>>,
    Arc<Mutex<Captured>>,
    Option<Arc<Mutex<SharedCapture>>>,
);

/// Redacted, bounded output snapshot read while a shell process is still alive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellSnapshot {
    /// Standard output captured so far, redacted and bounded.
    pub stdout: String,
    /// Standard error captured so far, redacted and bounded.
    pub stderr: String,
    /// Elapsed milliseconds since process start.
    pub duration_ms: u64,
    /// Total bytes observed across both streams so far.
    pub bytes_read: usize,
    /// Whether any output was truncated to stay within configured caps.
    pub truncated: bool,
}

/// Cheap cloneable handle for reading redacted, bounded output snapshots while
/// a [`super::ShellHandle`] is being waited on by another task.
#[derive(Clone)]
pub struct ShellSnapshotReader {
    pub(super) snapshot: SnapshotSources,
    pub(super) request: ShellRequest,
    pub(super) limits: ShellLimits,
    pub(super) clock: Clock,
    pub(super) cap: usize,
}

impl ShellSnapshotReader {
    /// Reads the bounded, redacted output captured so far without waiting for exit.
    #[must_use]
    pub fn snapshot(&self) -> ShellSnapshot {
        let decoded = decode_snapshot(
            &self.snapshot,
            &self.request,
            self.cap,
            self.limits.max_model_bytes,
        );
        ShellSnapshot {
            stdout: decoded.stdout,
            stderr: decoded.stderr,
            duration_ms: self.clock.elapsed_ms(),
            bytes_read: decoded.bytes_read,
            truncated: decoded.truncated,
        }
    }
}

pub(super) fn decode_snapshot(
    snapshot: &SnapshotSources,
    request: &ShellRequest,
    cap: usize,
    budget: usize,
) -> Decoded {
    let stdout = lock_or_recover(&snapshot.0).clone();
    let stderr = lock_or_recover(&snapshot.1).clone();
    let merged = snapshot
        .2
        .as_ref()
        .map(|shared| lock_or_recover(shared).clone());
    decode(&Decode {
        request,
        stdout: &stdout,
        stderr: &stderr,
        merged: merged.as_ref(),
        cap,
        budget,
    })
}
