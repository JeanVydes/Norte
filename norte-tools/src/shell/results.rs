//! What a call returns: the rendered text and the structured summary.

use super::{
    Error, ExitStatus, Part, Result, ShellCode, ShellOutput, ShellRenderer, ToolOutput,
    waiting::Wait,
};

pub(super) fn render(renderer: &dyn ShellRenderer, output: &ShellOutput) -> Result<ToolOutput> {
    let body = renderer.render(output);
    let structured = serde_json::to_value(output)?;
    let is_error = !matches!(output.code, ShellCode::Success);
    Ok(ToolOutput {
        parts: vec![Part::text(body)],
        structured: Some(structured),
        is_error,
    })
}

/// The invocation as one line, for the audit record. It is redacted before it
/// is logged, because an argument is often where a secret lives.
pub(super) fn describe_command(shell: &str, script: &str) -> String {
    format!("{shell} -c {script}")
}

/// How the process ended, from its status, how the wait stopped, and whether
/// reading it failed.
pub(super) fn outcome(
    status: &std::io::Result<ExitStatus>,
    how: Wait,
    read_failed: bool,
) -> (ShellCode, Option<i32>, Option<i32>) {
    let (exit_code, signal) = match status {
        Ok(status) => decompose_status(*status),
        Err(_) => (None, None),
    };
    let code = match how {
        Wait::Cancelled => ShellCode::Cancelled,
        Wait::TimedOut => ShellCode::Timeout,
        Wait::Exited | Wait::Detached if read_failed => ShellCode::IoError,
        Wait::Exited | Wait::Detached => match status {
            Ok(status) if status.success() => ShellCode::Success,
            Ok(_) if signal.is_some() => ShellCode::Signaled,
            Ok(_) => ShellCode::NonZeroExit,
            Err(_) => ShellCode::IoError,
        },
    };
    (code, exit_code, signal)
}

pub(super) fn wait_reason(status: &std::io::Result<ExitStatus>) -> Option<String> {
    match status {
        Ok(_) => None,
        Err(error) => Some(format!("waiting for the process failed: {error}")),
    }
}

pub(super) fn append(reason: Option<String>, note: &str) -> String {
    match reason {
        Some(existing) => format!("{existing}; {note}"),
        None => note.to_owned(),
    }
}

pub(super) fn stdin_code(error: &Error) -> ShellCode {
    match error {
        Error::BlobNotFound(_) | Error::InvalidInput(_) => ShellCode::InvalidInput,
        _ => ShellCode::IoError,
    }
}

pub(super) fn decompose_status(status: ExitStatus) -> (Option<i32>, Option<i32>) {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        (status.code(), status.signal())
    }
    #[cfg(not(unix))]
    {
        (status.code(), None)
    }
}

pub(super) fn finish_output(
    handle: &super::handle::ShellHandle,
    waited: &super::waiting::Waited,
    drained: &super::waiting::Drained,
) -> ShellOutput {
    let read_error = drained
        .stdout
        .error
        .clone()
        .or_else(|| drained.stderr.error.clone());
    let (code, exit_code, signal) = outcome(&waited.status, waited.how, read_error.is_some());
    let mut reason = wait_reason(&waited.status);
    if let Some(error) = read_error {
        reason = Some(append(
            reason,
            &format!("reading the output failed: {error}"),
        ));
    }
    if !drained.complete {
        reason = Some(append(
            reason,
            "the output pipes were still open after the drain deadline; output may be incomplete",
        ));
    }
    let decoded = super::decode(&super::Decode {
        request: &handle.request,
        stdout: &drained.stdout,
        stderr: &drained.stderr,
        merged: drained.merged.as_ref(),
        cap: handle.cap,
        budget: handle.limits.max_model_bytes,
    });
    let mut output_hash = decoded.stdout.as_bytes().to_vec();
    output_hash.extend_from_slice(decoded.stderr.as_bytes());
    ShellOutput {
        code,
        exit_code,
        signal,
        stdout: decoded.stdout,
        stderr: decoded.stderr,
        duration_ms: handle.clock.elapsed_ms(),
        bytes_read: decoded.bytes_read,
        truncated: decoded.truncated,
        cwd: handle.request.cwd.clone(),
        summary: decoded.summary,
        reason,
        request_digest: handle.clock.digest,
        output_hash: super::Digest::of(&output_hash),
        started_at: handle.clock.started_at,
        ended_at: super::Timestamp::now(),
    }
}
