//! The text a result becomes: the renderer the model reads.

use super::ShellOutput;

/// Packs a [`ShellOutput`] into the text and structure the model receives.
pub trait ShellRenderer: Send + Sync {
    /// Packs `output` into the text the model receives.
    fn render(&self, output: &ShellOutput) -> String;
}

/// The default context renderer: enough for a model to decide what to do next.
#[derive(Clone, Copy, Debug, Default)]
pub struct PlainShellRenderer;

impl ShellRenderer for PlainShellRenderer {
    fn render(&self, output: &ShellOutput) -> String {
        use std::fmt::Write as _;

        let mut rendered = String::new();
        let _ = writeln!(rendered, "code: {:?}", output.code);
        let _ = writeln!(rendered, "exit_code: {:?}", output.exit_code);
        if let Some(signal) = output.signal {
            let _ = writeln!(rendered, "signal: {signal}");
        }
        let _ = writeln!(rendered, "duration_ms: {}", output.duration_ms);
        let _ = writeln!(rendered, "bytes_read: {}", output.bytes_read);
        if output.truncated {
            rendered.push_str("truncated: true\n");
        }
        if let Some(cwd) = &output.cwd {
            let _ = writeln!(rendered, "cwd: {}", cwd.display());
        }
        if let Some(reason) = &output.reason {
            let _ = writeln!(rendered, "reason: {reason}");
        }
        if !output.stdout.is_empty() {
            rendered.push_str("stdout:\n");
            rendered.push_str(&output.stdout);
            if !output.stdout.ends_with('\n') {
                rendered.push('\n');
            }
        }
        if !output.stderr.is_empty() {
            rendered.push_str("stderr:\n");
            rendered.push_str(&output.stderr);
            if !output.stderr.ends_with('\n') {
                rendered.push('\n');
            }
        }
        if let Some(summary) = &output.summary {
            rendered.push_str("summary:\n");
            rendered.push_str(summary);
        }
        rendered
    }
}
