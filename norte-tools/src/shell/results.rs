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
