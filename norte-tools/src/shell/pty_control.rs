//! Cloneable bounded control handle for Unix PTY input and resize operations.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use norte_core::Cancellation;
use tokio::sync::mpsc;

use super::pty_types::{PtyLimits, PtySize, ShellControlKey, TerminalControlError};

pub(super) const MAX_PENDING_COMMANDS: usize = 64;

pub(super) enum WriterCommand {
    Bytes(Vec<u8>),
    Resize(PtySize),
}

/// Cloneable bounded control handle for sending input, control keys, and resize
/// events to a running PTY process without sharing locks over the master FD.
#[derive(Clone)]
pub(super) struct PtyController {
    tx: mpsc::Sender<WriterCommand>,
    pending_bytes: Arc<AtomicUsize>,
    closed: Arc<AtomicBool>,
    stop: Cancellation,
    max_write_bytes: usize,
    max_pending_bytes: usize,
    max_rows: u16,
    max_cols: u16,
}

impl PtyController {
    pub(super) fn new(
        tx: mpsc::Sender<WriterCommand>,
        pending_bytes: Arc<AtomicUsize>,
        stop: Cancellation,
        limits: PtyLimits,
    ) -> Self {
        Self {
            tx,
            pending_bytes,
            closed: Arc::new(AtomicBool::new(false)),
            stop,
            max_write_bytes: limits.max_write_bytes,
            max_pending_bytes: limits.max_pending_write_bytes,
            max_rows: limits.max_rows,
            max_cols: limits.max_cols,
        }
    }

    pub(super) fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.stop.cancel();
    }

    pub(super) fn write_bytes(
        &self,
        bytes: Vec<u8>,
    ) -> std::result::Result<(), TerminalControlError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(TerminalControlError::Closed);
        }
        if bytes.len() > self.max_write_bytes {
            return Err(TerminalControlError::WriteTooLarge {
                limit: self.max_write_bytes,
            });
        }
        let len = bytes.len();
        self.reserve_bytes(len)?;
        match self.tx.try_send(WriterCommand::Bytes(bytes)) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => {
                self.pending_bytes.fetch_sub(len, Ordering::AcqRel);
                Err(TerminalControlError::Backpressure)
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                self.pending_bytes.fetch_sub(len, Ordering::AcqRel);
                Err(TerminalControlError::Closed)
            }
        }
    }

    pub(super) fn send_key(
        &self,
        key: ShellControlKey,
    ) -> std::result::Result<(), TerminalControlError> {
        self.write_bytes(key.as_bytes().to_vec())
    }

    pub(super) fn resize(&self, size: PtySize) -> std::result::Result<(), TerminalControlError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(TerminalControlError::Closed);
        }
        let clamped = size.clamp_to(self.max_rows, self.max_cols);
        match self.tx.try_send(WriterCommand::Resize(clamped)) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => Err(TerminalControlError::Backpressure),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(TerminalControlError::Closed),
        }
    }

    fn reserve_bytes(&self, len: usize) -> std::result::Result<(), TerminalControlError> {
        let mut current = self.pending_bytes.load(Ordering::Acquire);
        loop {
            let next = current
                .checked_add(len)
                .filter(|total| *total <= self.max_pending_bytes)
                .ok_or(TerminalControlError::Backpressure)?;
            match self.pending_bytes.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Ok(()),
                Err(observed) => current = observed,
            }
        }
    }
}

/// Public cloneable control handle for interacting with a running PTY while
/// another task owns [`super::ShellHandle::wait`].
///
/// Operations return `Ok(())` once **accepted into the bounded ordered PTY
/// queue**; they do not guarantee the OS write or resize completed if the
/// process exits or closes before the writer task drains the command.
#[derive(Clone)]
pub struct TerminalControl(PtyController);

impl TerminalControl {
    pub(super) fn new(controller: PtyController) -> Self {
        Self(controller)
    }

    /// Sends raw bytes to the PTY through its bounded ordered queue.
    ///
    /// # Errors
    /// Returns [`TerminalControlError`] on oversize, backpressure, or close.
    pub fn write_input(&self, bytes: Vec<u8>) -> std::result::Result<(), TerminalControlError> {
        self.0.write_bytes(bytes)
    }

    /// Sends a typed control key to the PTY.
    ///
    /// # Errors
    /// Returns [`TerminalControlError`] on backpressure or close.
    pub fn send_key(&self, key: ShellControlKey) -> std::result::Result<(), TerminalControlError> {
        self.0.send_key(key)
    }

    /// Sends `Ctrl+C` (`\x03`) without cancelling the shell handle.
    ///
    /// # Errors
    /// Returns [`TerminalControlError`] on backpressure or close.
    pub fn interrupt(&self) -> std::result::Result<(), TerminalControlError> {
        self.send_key(ShellControlKey::CtrlC)
    }

    /// Resizes the PTY and its virtual screen projection.
    ///
    /// # Errors
    /// Returns [`TerminalControlError`] on backpressure or close.
    pub fn resize(&self, size: PtySize) -> std::result::Result<(), TerminalControlError> {
        self.0.resize(size)
    }
}
