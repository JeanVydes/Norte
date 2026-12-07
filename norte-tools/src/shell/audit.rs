//! The audit trail of one call.

use super::{Arc, ShellOutput, ShellTool};

pub(super) fn audit(output: &ShellOutput, command_line: &str) {
    tracing::info!(
        target: "norte.audit",
        command = command_line,
        cwd = ?output.cwd,
        code = ?output.code,
        exit_code = ?output.exit_code,
        signal = ?output.signal,
        duration_ms = output.duration_ms,
        bytes_read = output.bytes_read,
        truncated = output.truncated,
        reason = ?output.reason,
        request_digest = %output.request_digest,
        output_hash = %output.output_hash,
        started_at = %output.started_at,
        ended_at = %output.ended_at,
        "command executed"
    );
}

/// Convenience: build the default suite's command tool as an erased function.
#[must_use]
pub fn shell_tool() -> Arc<dyn norte_core::AnyFunction> {
    Arc::new(ShellTool::new().into_declaration())
}
