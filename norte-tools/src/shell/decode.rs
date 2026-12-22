//! Turning what was read into what the model sees: the retained text, the
//! truncation markers and the structured summary.

use super::{
    Decode, Decoded, Digest, Instant, ShellCode, ShellOutput, ShellRequest, Timestamp,
    redact::lossy,
};

/// Where a request's start time and identity came from, so a failure that
/// happens before anything runs still reports an auditable record.
#[derive(Clone, Copy)]
pub(super) struct Clock {
    pub(super) started: Instant,
    pub(super) started_at: Timestamp,
    pub(super) digest: Digest,
}

impl Clock {
    pub(super) fn start(digest: Digest) -> Self {
        Self {
            started: Instant::now(),
            started_at: Timestamp::now(),
            digest,
        }
    }

    pub(super) fn failed(&self, code: ShellCode, reason: impl Into<String>) -> ShellOutput {
        ShellOutput::failed(
            code,
            reason,
            self.started.elapsed(),
            self.digest,
            self.started_at,
        )
    }

    pub(super) fn elapsed_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

/// Turns what was read into what the model sees: the retained text, the
/// truncation markers, the structured summary, and the bounded model text.
pub(super) fn decode(input: &Decode<'_>) -> Decoded {
    let mut truncated = input.stdout.dropped || input.stderr.dropped;
    let bytes_read = input.stdout.total.saturating_add(input.stderr.total);

    let (stdout, stderr) = if let Some(merged) = input.merged {
        truncated |= merged.dropped;
        let mut stdout = merged.text();
        if merged.dropped {
            stdout.push_str(&cap_marker(input.cap, "output"));
        }
        (stdout, String::new())
    } else {
        let mut stdout = lossy(&input.stdout.head);
        let mut stderr = lossy(&input.stderr.head);
        if input.stdout.dropped {
            stdout.push_str(&cap_marker(input.cap, "stdout"));
        }
        if input.stderr.dropped {
            stderr.push_str(&cap_marker(input.cap, "stderr"));
        }
        (stdout, stderr)
    };

    // The summary reads the retained output, not the capped head: the tail of
    // what the process wrote is the useful part.
    let (tail, scan) = build_views(input);
    let summary = build_summary(input.request, &tail, &scan, input.budget);

    let (stdout, stdout_cut) = clip(&stdout, input.budget);
    let (stderr, stderr_cut) = clip(&stderr, input.budget);
    truncated |= stdout_cut || stderr_cut;

    Decoded {
        stdout,
        stderr,
        truncated,
        summary,
        bytes_read,
    }
}

/// What the summary reads: the last of the output for its tail, and the
/// retained text to match patterns against.
pub(super) fn build_views(input: &Decode<'_>) -> (String, Vec<String>) {
    if let Some(merged) = input.merged {
        return (merged.last(), vec![merged.retained()]);
    }
    let tail = format!("{}{}", input.stdout.last(), input.stderr.last());
    (tail, vec![input.stdout.retained(), input.stderr.retained()])
}

/// The optional structured summary: the tail of the output and/or the lines
/// that match any host-supplied literal pattern (FR-TOOL-BASH-3).
pub(super) fn build_summary(
    request: &ShellRequest,
    tail: &str,
    scan: &[String],
    budget: usize,
) -> Option<String> {
    let mut sections: Vec<String> = Vec::new();
    if let Some(lines) = request.summary_lines {
        sections.push(format!("tail:\n{}", tail_lines(tail, lines)));
    }
    if !request.summary_patterns.is_empty() {
        sections.push(format!(
            "matches:\n{}",
            matching_lines(scan, &request.summary_patterns)
        ));
    }
    if sections.is_empty() {
        return None;
    }
    Some(clip(&sections.join("\n"), budget).0)
}

pub(super) fn matching_lines(texts: &[String], patterns: &[String]) -> String {
    let mut found: Vec<&str> = Vec::new();
    for text in texts {
        for line in text.lines() {
            let hit = patterns
                .iter()
                .any(|pattern| !pattern.is_empty() && line.contains(pattern.as_str()));
            if hit {
                found.push(line);
            }
        }
    }
    found.join("\n")
}

/// Keeps at most `budget` bytes of `text`, both ends, with a marker in the
/// middle; returns whether anything was left out.
pub(super) fn clip(text: &str, budget: usize) -> (String, bool) {
    if text.len() <= budget {
        return (text.to_owned(), false);
    }
    let half = budget / 2;
    let head_end = floor_boundary(text, half);
    let tail_start = ceil_boundary(text, text.len().saturating_sub(half));
    let elided = text
        .len()
        .saturating_sub(head_end)
        .saturating_sub(text.len().saturating_sub(tail_start));
    let head = text.get(..head_end).unwrap_or_default();
    let tail = text.get(tail_start..).unwrap_or_default();
    let clipped = format!("{head}\n[… {elided} bytes elided …]\n{tail}");
    (clipped, true)
}

/// The last index at or below `index` that starts a character.
pub(super) fn floor_boundary(text: &str, index: usize) -> usize {
    let mut index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index = index.saturating_sub(1);
    }
    index
}

/// The first index at or above `index` that starts a character.
pub(super) fn ceil_boundary(text: &str, index: usize) -> usize {
    let mut index = index.min(text.len());
    while index < text.len() && !text.is_char_boundary(index) {
        index = index.saturating_add(1);
    }
    index
}

pub(super) fn cap_marker(cap: usize, stream: &str) -> String {
    format!("[{stream} truncated at {cap} bytes]\n")
}

pub(super) fn tail_lines(text: &str, lines: usize) -> String {
    let collected: Vec<&str> = text.lines().collect();
    let start = collected.len().saturating_sub(lines);
    collected.get(start..).unwrap_or_default().join("\n")
}
