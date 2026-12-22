//! Bounded async reader and writer helper tasks for Unix PTY sessions.
#![cfg(unix)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use norte_core::sync::lock_or_recover;
use norte_core::{Cancellation, ToolContext, ToolProgress, ToolStream};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::capture::Captured;
use super::capture::reader::Redactor;
use super::pty_control::WriterCommand;
use super::terminal::TerminalState;

const READ_BUFFER: usize = 8192;

/// Guarantees `TerminalState` always reaches EOF even if the reader task is
/// aborted on drain timeout, handle drop, or dropped `wait()` future.
struct EofGuard(Option<Arc<TerminalState>>);

impl EofGuard {
    fn finish_normal(mut self) {
        if let Some(terminal) = self.0.take() {
            terminal.mark_eof(false);
        }
    }
}

impl Drop for EofGuard {
    fn drop(&mut self) {
        if let Some(terminal) = self.0.take() {
            terminal.mark_eof(true);
        }
    }
}

pub(super) fn spawn_writer(
    mut writer: pty_process::OwnedWritePty,
    mut rx: mpsc::Receiver<WriterCommand>,
    pending_bytes: Arc<AtomicUsize>,
    stop: Cancellation,
    terminal: Arc<TerminalState>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            let command = tokio::select! {
                biased;
                () = stop.cancelled() => break,
                next = rx.recv() => match next {
                    Some(cmd) => cmd,
                    None => break,
                },
            };
            match command {
                WriterCommand::Bytes(bytes) => {
                    let len = bytes.len();
                    let write_res = tokio::select! {
                        biased;
                        () = stop.cancelled() => {
                            pending_bytes.fetch_sub(len, Ordering::AcqRel);
                            break;
                        }
                        res = writer.write_all(&bytes) => res,
                    };
                    pending_bytes.fetch_sub(len, Ordering::AcqRel);
                    if write_res.is_err() {
                        break;
                    }
                    let _ = writer.flush().await;
                }
                WriterCommand::Resize(size) => {
                    match writer.resize(pty_process::Size::new(size.rows, size.cols)) {
                        Ok(()) => terminal.set_size(size),
                        Err(pty_process::Error::Io(err))
                            if err.raw_os_error() == Some(nix::errno::Errno::EIO as i32)
                                || err.kind() == std::io::ErrorKind::BrokenPipe =>
                        {
                            break;
                        }
                        Err(_) => {}
                    }
                }
            }
        }
    })
}

pub(super) fn spawn_reader(
    mut reader: pty_process::OwnedReadPty,
    context: ToolContext,
    secrets: Arc<[String]>,
    cap: usize,
    capture: Arc<Mutex<Captured>>,
    terminal: Arc<TerminalState>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let eof_guard = EofGuard(Some(Arc::clone(&terminal)));
        let mut redactor = Redactor::new(secrets);
        let mut buffer = vec![0u8; READ_BUFFER];
        let mut sent = 0usize;
        let mut io_failed = false;
        loop {
            match reader.read(&mut buffer).await {
                Ok(0) => break,
                Ok(read) => {
                    {
                        let mut cap_guard = lock_or_recover(&capture);
                        cap_guard.total = cap_guard.total.saturating_add(read);
                    }
                    let clean = buffer
                        .get(..read)
                        .map_or_else(Vec::new, |chunk| redactor.feed(chunk));
                    emit_pty(&context, &capture, &terminal, cap, &clean, &mut sent);
                }
                // Linux reports EIO when the PTY slave side closes.
                Err(error) if error.raw_os_error() == Some(nix::errno::Errno::EIO as i32) => break,
                Err(error) => {
                    lock_or_recover(&capture).error = Some(error.to_string());
                    io_failed = true;
                    break;
                }
            }
        }
        let rest = redactor.finish();
        emit_pty(&context, &capture, &terminal, cap, &rest, &mut sent);
        if io_failed {
            drop(eof_guard);
        } else {
            eof_guard.finish_normal();
        }
        lock_or_recover(&capture).finished = true;
        context.emit(ToolProgress {
            stream: ToolStream::Stdout,
            bytes: Vec::new(),
            last: true,
        });
    })
}

fn emit_pty(
    context: &ToolContext,
    capture: &Arc<Mutex<Captured>>,
    terminal: &Arc<TerminalState>,
    cap: usize,
    clean: &[u8],
    sent: &mut usize,
) {
    if clean.is_empty() {
        return;
    }
    lock_or_recover(capture).push(clean);
    terminal.push(clean);
    let budget = cap.saturating_sub(*sent);
    if budget > 0 {
        let take = budget.min(clean.len());
        context.emit(ToolProgress {
            stream: ToolStream::Stdout,
            bytes: clean.get(..take).unwrap_or_default().to_vec(),
            last: false,
        });
        *sent = sent.saturating_add(take);
    }
}
