//! Typed interactive PTY request, limits, control key, and projection models.

use super::{Deserialize, JsonSchema, Serialize};

/// Process I/O backend selected for one shell invocation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ShellMode {
    /// Separate stdin, stdout, and stderr OS pipes (default).
    #[default]
    Pipes,
    /// Interactive pseudoterminal (PTY) with combined terminal output stream.
    Pty,
}

/// Terminal dimensions in character cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PtySize {
    /// Number of visible terminal rows (clamped to host ceiling, minimum 1).
    pub rows: u16,
    /// Number of visible terminal columns (clamped to host ceiling, minimum 1).
    pub cols: u16,
}

impl Default for PtySize {
    fn default() -> Self {
        Self { rows: 24, cols: 80 }
    }
}

impl PtySize {
    /// Clamps `self` into `1..=max_rows` and `1..=max_cols`.
    #[must_use]
    pub fn clamp_to(self, max_rows: u16, max_cols: u16) -> Self {
        let rows = self.rows.max(1).min(max_rows.max(1));
        let cols = self.cols.max(1).min(max_cols.max(1));
        Self { rows, cols }
    }
}

/// Optional per-request PTY settings applied only when `mode == ShellMode::Pty`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PtyOptions {
    /// Initial terminal dimensions; defaults to host `PtyLimits::default_size`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<PtySize>,
    /// Requested `TERM` environment value when not overridden by host env.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub term: Option<String>,
}

/// Host bounds governing interactive PTY sessions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PtyLimits {
    /// Whether `ShellMode::Pty` is permitted. Off by default so operators opt in.
    pub enabled: bool,
    /// Default terminal dimensions when a request omits `pty.size`.
    pub default_size: PtySize,
    /// Maximum allowed terminal rows.
    pub max_rows: u16,
    /// Maximum allowed terminal columns.
    pub max_cols: u16,
    /// Maximum scrollback lines retained by the virtual screen parser.
    pub max_scrollback: usize,
    /// Maximum bytes accepted in one interactive write request.
    pub max_write_bytes: usize,
    /// Maximum bytes buffered in the ordered pending PTY write queue.
    pub max_pending_write_bytes: usize,
    /// Maximum bytes returned by one cursor-based incremental read.
    pub max_read_chunk_bytes: usize,
}

impl Default for PtyLimits {
    fn default() -> Self {
        Self {
            enabled: false,
            default_size: PtySize::default(),
            max_rows: 200,
            max_cols: 400,
            max_scrollback: 1000,
            max_write_bytes: 64 * 1024,
            max_pending_write_bytes: 256 * 1024,
            max_read_chunk_bytes: 64 * 1024,
        }
    }
}

/// Canonical interactive keys and control sequences sent to a PTY process.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ShellControlKey {
    /// Carriage return (`\r`).
    Enter,
    /// Horizontal tab (`\t`).
    Tab,
    /// Escape (`\x1b`).
    Escape,
    /// DEL / Backspace (`\x7f`).
    Backspace,
    /// Delete forward (`\x1b[3~`).
    Delete,
    /// Arrow up (`\x1b[A`).
    Up,
    /// Arrow down (`\x1b[B`).
    Down,
    /// Arrow right (`\x1b[C`).
    Right,
    /// Arrow left (`\x1b[D`).
    Left,
    /// Home (`\x1b[H`).
    Home,
    /// End (`\x1b[F`).
    End,
    /// Page up (`\x1b[5~`).
    PageUp,
    /// Page down (`\x1b[6~`).
    PageDown,
    /// Interrupt foreground process group (`\x03`).
    CtrlC,
    /// End-of-transmission (`\x04`).
    CtrlD,
    /// Suspend foreground process group (`\x1a`).
    CtrlZ,
    /// Redraw screen (`\x0c`).
    CtrlL,
    /// Quit foreground process group (`\x1c`).
    CtrlBackslash,
}

impl ShellControlKey {
    /// Returns the canonical byte sequence for this key.
    #[must_use]
    pub const fn as_bytes(self) -> &'static [u8] {
        match self {
            Self::Enter => b"\r",
            Self::Tab => b"\t",
            Self::Escape => b"\x1b",
            Self::Backspace => b"\x7f",
            Self::Delete => b"\x1b[3~",
            Self::Up => b"\x1b[A",
            Self::Down => b"\x1b[B",
            Self::Right => b"\x1b[C",
            Self::Left => b"\x1b[D",
            Self::Home => b"\x1b[H",
            Self::End => b"\x1b[F",
            Self::PageUp => b"\x1b[5~",
            Self::PageDown => b"\x1b[6~",
            Self::CtrlC => b"\x03",
            Self::CtrlD => b"\x04",
            Self::CtrlZ => b"\x1a",
            Self::CtrlL => b"\x0c",
            Self::CtrlBackslash => b"\x1c",
        }
    }
}

/// Which projection of the canonical redacted output stream to read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TerminalView {
    /// Redacted bytes read incrementally from the cursor.
    Raw,
    /// Lossy UTF-8 text view read incrementally from the cursor.
    #[default]
    Text,
    /// Virtual terminal screen state interpreted by `vt100`.
    Screen,
}

/// Bounded projection returned by incremental terminal reads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "view", rename_all = "snake_case")]
pub enum ShellProjection {
    /// Redacted raw byte slice from the canonical output stream.
    ///
    /// Note: JSON serialization expands each byte up to 4 bytes (`255,`), so
    /// reads cap returned byte count at `max_bytes / 4` (minimum 1 when
    /// `max_bytes > 0`) to keep serialized payloads bounded.
    Raw {
        /// Bytes returned starting at the requested cursor (or `base` on gap).
        bytes: Vec<u8>,
        /// Cursor to pass on the next incremental read.
        next_cursor: u64,
        /// Whether bytes before the requested cursor had already been evicted.
        gap: bool,
        /// Whether the output stream reached EOF.
        eof: bool,
        /// Whether the reader was aborted/interrupted before clean EOF.
        #[serde(default)]
        interrupted: bool,
    },
    /// Lossy UTF-8 text slice from the canonical output stream.
    Text {
        /// Redacted text starting at the requested cursor (or `base` on gap).
        text: String,
        /// Cursor to pass on the next incremental read.
        next_cursor: u64,
        /// Whether bytes before the requested cursor had already been evicted.
        gap: bool,
        /// Whether the output stream reached EOF.
        eof: bool,
        /// Whether the reader was aborted/interrupted before clean EOF.
        #[serde(default)]
        interrupted: bool,
    },
    /// Interpreted virtual terminal screen grid state.
    Screen {
        /// Plain-text rendering of the visible terminal grid (capped to `max_bytes`).
        contents: String,
        /// Visible row count.
        rows: u16,
        /// Visible column count.
        cols: u16,
        /// Zero-based cursor row.
        cursor_row: u16,
        /// Zero-based cursor column.
        cursor_col: u16,
        /// Whether the alternate screen buffer is active.
        alternate_screen: bool,
        /// Whether `contents` was truncated to fit `max_bytes`.
        #[serde(default)]
        truncated: bool,
        /// Current total stream cursor.
        next_cursor: u64,
        /// Whether bytes before the requested cursor had already been evicted.
        gap: bool,
        /// Whether the output stream reached EOF.
        eof: bool,
        /// Whether the reader was aborted/interrupted before clean EOF.
        #[serde(default)]
        interrupted: bool,
    },
}

/// Errors returned by interactive PTY control operations on [`super::ShellHandle`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalControlError {
    /// The shell handle is running in pipe mode rather than PTY mode.
    NotPty,
    /// The write payload exceeds `PtyLimits::max_write_bytes`.
    WriteTooLarge {
        /// Configured single-write limit.
        limit: usize,
    },
    /// The pending write queue is full.
    Backpressure,
    /// The PTY writer task has already closed or finished.
    Closed,
}

impl std::fmt::Display for TerminalControlError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotPty => formatter
                .write_str("interactive terminal control is unavailable for pipe-mode processes"),
            Self::WriteTooLarge { limit } => {
                write!(
                    formatter,
                    "write payload exceeds configured maximum ({limit} bytes)"
                )
            }
            Self::Backpressure => formatter.write_str("pending PTY write queue is full"),
            Self::Closed => formatter.write_str("PTY input channel is closed"),
        }
    }
}

impl std::error::Error for TerminalControlError {}
