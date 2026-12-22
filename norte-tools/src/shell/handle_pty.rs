//! PTY-specific inspection and control forwarding methods on [`ShellHandle`].

use super::handle::ShellHandle;
use super::pty_control::TerminalControl;
use super::pty_types::{PtySize, ShellControlKey, TerminalControlError};
use super::terminal::TerminalReader;

impl ShellHandle {
    /// Returns a cloneable cursor/screen reader for PTY handles.
    #[must_use]
    pub fn terminal_reader(&self) -> Option<TerminalReader> {
        self.terminal.clone()
    }

    /// Returns a cloneable control handle for interacting while `wait()` runs elsewhere.
    #[must_use]
    pub fn terminal_control(&self) -> Option<TerminalControl> {
        self.pty.clone().map(TerminalControl::new)
    }

    /// Sends bytes to a PTY through its bounded ordered queue.
    ///
    /// # Errors
    /// Returns [`TerminalControlError`] on pipe mode, oversize, backpressure, or close.
    pub fn write_input(&self, bytes: Vec<u8>) -> std::result::Result<(), TerminalControlError> {
        self.pty
            .as_ref()
            .ok_or(TerminalControlError::NotPty)?
            .write_bytes(bytes)
    }

    /// Sends a typed control key to a PTY.
    ///
    /// # Errors
    /// Returns [`TerminalControlError`] on pipe mode, backpressure, or close.
    pub fn send_key(&self, key: ShellControlKey) -> std::result::Result<(), TerminalControlError> {
        self.pty
            .as_ref()
            .ok_or(TerminalControlError::NotPty)?
            .send_key(key)
    }

    /// Sends `Ctrl+C` (`\x03`) without cancelling the shell handle.
    ///
    /// # Errors
    /// Returns [`TerminalControlError`] on pipe mode, backpressure, or close.
    pub fn interrupt(&self) -> std::result::Result<(), TerminalControlError> {
        self.send_key(ShellControlKey::CtrlC)
    }

    /// Resizes a PTY session and its virtual screen projection.
    ///
    /// # Errors
    /// Returns [`TerminalControlError`] on pipe mode, backpressure, or close.
    pub fn resize(&self, size: PtySize) -> std::result::Result<(), TerminalControlError> {
        self.pty
            .as_ref()
            .ok_or(TerminalControlError::NotPty)?
            .resize(size)
    }
}
