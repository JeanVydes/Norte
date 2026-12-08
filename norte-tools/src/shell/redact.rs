//! Keeping a host secret out of the model's view: the byte-level replacement and
//! the redaction of the retained output.

use super::{Arc, Captured, Mutex, ToolContext, ToolProgress, ToolStream, Value, lock_or_recover};

/// What a redacted secret becomes in output, progress and the audit record.
const REDACTED: &[u8] = b"[redacted]";

/// Closes the streams whose reader was abandoned mid-way, so a consumer waiting
/// for the end of the stream still sees it.
pub(super) fn close_abandoned(
    context: &ToolContext,
    merge: bool,
    stdout: &Arc<Mutex<Captured>>,
    stderr: &Arc<Mutex<Captured>>,
) {
    let stdout_finished = lock_or_recover(stdout).finished;
    let stderr_finished = lock_or_recover(stderr).finished;
    if !stdout_finished {
        context.emit(ToolProgress {
            stream: ToolStream::Stdout,
            bytes: Vec::new(),
            last: true,
        });
    }
    if !merge && !stderr_finished {
        context.emit(ToolProgress {
            stream: ToolStream::Stderr,
            bytes: Vec::new(),
            last: true,
        });
    }
}

/// The bytes of a text, with invalid sequences replaced rather than refused.
pub(super) fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Replaces every secret, longest first, in one buffer.
///
/// The secrets are expected longest first, which is how
/// [`crate::ShellTool::with_secrets`] leaves them: replacing a shorter secret first
/// would leave the tail of a longer one in place.
pub(super) fn redact_bytes(haystack: &[u8], secrets: &[String]) -> Vec<u8> {
    let mut clean = haystack.to_vec();
    for secret in secrets {
        clean = replace_bytes(&clean, secret.as_bytes(), REDACTED);
    }
    clean
}

pub(super) fn redact(text: &str, secrets: &[String]) -> String {
    lossy(&redact_bytes(text.as_bytes(), secrets))
}

pub(super) fn redact_value(value: &mut Value, secrets: &[String]) {
    match value {
        Value::String(text) => *text = redact(text, secrets),
        Value::Array(items) => {
            for item in items.iter_mut() {
                redact_value(item, secrets);
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                redact_value(item, secrets);
            }
        }
        _ => {}
    }
}

pub(super) fn replace_bytes(haystack: &[u8], needle: &[u8], with: &[u8]) -> Vec<u8> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return haystack.to_vec();
    }
    let mut out = Vec::with_capacity(haystack.len());
    let mut rest = haystack;
    while let Some(at) = find_bytes(rest, needle) {
        let head = rest.get(..at).unwrap_or_default();
        out.extend_from_slice(head);
        out.extend_from_slice(with);
        rest = rest
            .get(at.saturating_add(needle.len())..)
            .unwrap_or_default();
    }
    out.extend_from_slice(rest);
    out
}

pub(super) fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}
