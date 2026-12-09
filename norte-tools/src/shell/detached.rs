//! The answer to a call that was detached while it ran.

use std::sync::{Arc, Mutex};

use jiff::Timestamp;
use norte_core::sync::lock_or_recover;
use norte_core::{Digest, Result, ToolOutput};

use super::{Captured, Clock, Decode, ShellCode, ShellOutput, ShellRequest, ShellTool, decode};

impl ShellTool {
    /// The answer to a call that was detached while it ran.
    ///
    /// It reports what has arrived, not what the process will produce: the
    /// process is still alive and its output belongs to whoever detached it.
    /// The exit status is absent because there is none yet — the call did not
    /// end, it was let go of.
    pub(super) fn detached_output(
        &self,
        request: &ShellRequest,
        snapshot: &(Arc<Mutex<Captured>>, Arc<Mutex<Captured>>),
        cap: usize,
        clock: &Clock,
        command_line: &str,
    ) -> Result<ToolOutput> {
        let stdout = lock_or_recover(&snapshot.0).clone();
        let stderr = lock_or_recover(&snapshot.1).clone();
        // A detached call does not report the merged view: its reader is still
        // writing into it, and two streams reported apart say more than one
        // that is still filling up.
        let merged = None;
        let decoded = decode(&Decode {
            request,
            stdout: &stdout,
            stderr: &stderr,
            merged: merged.as_ref(),
            cap,
            budget: self.limits.max_model_bytes,
        });
        let mut output_hash = decoded.stdout.as_bytes().to_vec();
        output_hash.extend_from_slice(decoded.stderr.as_bytes());
        let output = ShellOutput {
            code: ShellCode::Detached,
            exit_code: None,
            signal: None,
            stdout: decoded.stdout,
            stderr: decoded.stderr,
            duration_ms: clock.elapsed_ms(),
            bytes_read: decoded.bytes_read,
            truncated: decoded.truncated,
            cwd: request.cwd.clone(),
            summary: decoded.summary,
            reason: Some(
                "the caller stopped waiting; the process is still running and what it \
                 writes from now on is not part of this result"
                    .to_owned(),
            ),
            request_digest: clock.digest,
            output_hash: Digest::of(&output_hash),
            started_at: clock.started_at,
            ended_at: Timestamp::now(),
        };
        self.report(&output, command_line)
    }
}
