//! Canonical bounded cursor ring buffer and virtual `vt100` screen state.

use std::num::NonZeroU16;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use norte_core::Cancellation;
use norte_core::sync::lock_or_recover;
use tokio::sync::Notify;

use super::pty_types::{PtySize, ShellProjection, TerminalView};
use super::redact::lossy;
use super::terminal_ring::{CursorRing, FrozenScreen};

/// Conservative per-cell memory estimate covering `vt100` attributes and storage.
const CELL_BYTES_ESTIMATE: usize = 16;

struct TerminalInner {
    ring: CursorRing,
    parser: Option<vt100::Parser>,
    frozen: Option<FrozenScreen>,
    max_scrollback: usize,
    eof: bool,
    interrupted: bool,
}

/// Shared canonical state updated strictly from the redacted output stream.
pub(super) struct TerminalState {
    inner: Mutex<TerminalInner>,
    updated: Notify,
    max_read_chunk: usize,
}

impl TerminalState {
    pub(super) fn new(
        cap: usize,
        max_read_chunk: usize,
        pty_screen: Option<(PtySize, usize)>,
    ) -> Arc<Self> {
        let (parser, max_scrollback) = match pty_screen {
            Some((size, scrollback)) => {
                let rows = NonZeroU16::new(size.rows.max(1)).unwrap_or(NonZeroU16::MIN);
                let cols = NonZeroU16::new(size.cols.max(1)).unwrap_or(NonZeroU16::MIN);
                (Some(vt100::Parser::new(rows, cols, scrollback)), scrollback)
            }
            None => (None, 0),
        };
        Arc::new(Self {
            inner: Mutex::new(TerminalInner {
                ring: CursorRing::new(cap),
                parser,
                frozen: None,
                max_scrollback,
                eof: false,
                interrupted: false,
            }),
            updated: Notify::new(),
            max_read_chunk,
        })
    }

    pub(super) fn push(&self, clean: &[u8]) {
        if clean.is_empty() {
            return;
        }
        {
            let mut inner = lock_or_recover(&self.inner);
            inner.ring.push(clean);
            if let Some(parser) = inner.parser.as_mut() {
                parser.process(clean);
            }
        }
        self.updated.notify_waiters();
    }

    pub(super) fn set_size(&self, size: PtySize) {
        let mut inner = lock_or_recover(&self.inner);
        if let Some(parser) = inner.parser.as_mut() {
            let rows = NonZeroU16::new(size.rows.max(1)).unwrap_or(NonZeroU16::MIN);
            let cols = NonZeroU16::new(size.cols.max(1)).unwrap_or(NonZeroU16::MIN);
            parser.set_size(rows, cols);
        }
    }

    /// Marks the stream closed (distinguishing clean EOF from abort/drop).
    pub(super) fn mark_eof(&self, interrupted: bool) {
        {
            let mut inner = lock_or_recover(&self.inner);
            if !inner.eof {
                inner.eof = true;
                inner.interrupted = interrupted;
            }
        }
        self.updated.notify_waiters();
    }

    /// Releases `vt100` scrollback memory on process exit while keeping the
    /// last visible screen snapshot readable (`C8.1-R03`).
    pub(super) fn freeze(&self) {
        let mut inner = lock_or_recover(&self.inner);
        if let Some(parser) = inner.parser.take() {
            inner.frozen = Some(FrozenScreen::from_parser(&parser));
        }
    }

    pub(super) fn retained_bytes(&self) -> usize {
        let inner = lock_or_recover(&self.inner);
        let screen_bytes = if let Some(parser) = inner.parser.as_ref() {
            let (rows, cols) = parser.screen().size();
            usize::from(rows.get())
                .saturating_add(inner.max_scrollback)
                .saturating_mul(usize::from(cols.get()))
                .saturating_mul(CELL_BYTES_ESTIMATE)
        } else {
            inner.frozen.as_ref().map_or(0, |f| f.contents.len())
        };
        inner.ring.bytes.len().saturating_add(screen_bytes)
    }

    pub(super) fn cursor(&self) -> u64 {
        lock_or_recover(&self.inner).ring.total_bytes
    }

    pub(super) fn read(
        &self,
        cursor: u64,
        max_bytes: Option<usize>,
        view: TerminalView,
    ) -> ShellProjection {
        let limit = max_bytes
            .unwrap_or(self.max_read_chunk)
            .min(self.max_read_chunk);
        let inner = lock_or_recover(&self.inner);
        let (eof, interrupted) = (inner.eof, inner.interrupted);
        match view {
            TerminalView::Raw => {
                // Account for JSON array expansion (`255,` = 4 bytes/raw byte).
                let raw_limit = if limit == 0 { 0 } else { (limit / 4).max(1) };
                let (bytes, next_cursor, gap) = inner.ring.read_from(cursor, raw_limit);
                ShellProjection::Raw {
                    bytes,
                    next_cursor,
                    gap,
                    eof,
                    interrupted,
                }
            }
            TerminalView::Text => {
                let (bytes, next_cursor, gap) = inner.ring.read_from(cursor, limit);
                ShellProjection::Text {
                    text: lossy(&bytes),
                    next_cursor,
                    gap,
                    eof,
                    interrupted,
                }
            }
            TerminalView::Screen => {
                let gap = cursor < inner.ring.base_offset;
                let next_cursor = inner.ring.total_bytes;
                if let Some(parser) = inner.parser.as_ref() {
                    FrozenScreen::from_parser(parser).to_projection(
                        limit,
                        next_cursor,
                        gap,
                        eof,
                        interrupted,
                    )
                } else if let Some(frozen) = inner.frozen.as_ref() {
                    frozen.to_projection(limit, next_cursor, gap, eof, interrupted)
                } else {
                    let (bytes, next, _) = inner.ring.read_from(cursor, limit);
                    ShellProjection::Text {
                        text: lossy(&bytes),
                        next_cursor: next,
                        gap,
                        eof,
                        interrupted,
                    }
                }
            }
        }
    }

    pub(super) async fn wait_output(
        &self,
        cursor: u64,
        timeout: Duration,
        cancellation: &Cancellation,
    ) -> bool {
        let work = async {
            loop {
                let notified = self.updated.notified();
                // Register waiter before locking inner so push()/mark_eof()
                // cannot race between dropping the mutex and awaiting notify.
                tokio::pin!(notified);
                notified.as_mut().enable();
                {
                    let inner = lock_or_recover(&self.inner);
                    if inner.ring.total_bytes > cursor || inner.eof {
                        return true;
                    }
                }
                notified.await;
            }
        };
        tokio::select! {
            biased;
            () = cancellation.cancelled() => false,
            res = tokio::time::timeout(timeout, work) => res.unwrap_or(false),
        }
    }
}

/// Cloneable read-only cursor handle for observing incremental output or the
/// virtual terminal screen while another task owns [`super::ShellHandle`].
#[derive(Clone)]
pub struct TerminalReader(Arc<TerminalState>);

impl TerminalReader {
    pub(super) fn new(state: Arc<TerminalState>) -> Self {
        Self(state)
    }

    /// Marks EOF on the underlying terminal state (clean or interrupted).
    pub(super) fn mark_eof(&self, interrupted: bool) {
        self.0.mark_eof(interrupted);
    }

    /// Freezes the visible screen and drops `vt100` scrollback memory.
    pub(super) fn freeze(&self) {
        self.0.freeze();
    }

    /// Returns a conservative byte footprint for retained ring and screen state
    /// (includes configured scrollback while running; exact snapshot once finished).
    #[must_use]
    pub fn retained_bytes(&self) -> usize {
        self.0.retained_bytes()
    }

    /// Returns the current absolute output cursor offset.
    #[must_use]
    pub fn cursor(&self) -> u64 {
        self.0.cursor()
    }

    /// Reads an incremental bounded projection starting at `cursor`.
    #[must_use]
    pub fn read(
        &self,
        cursor: u64,
        max_bytes: Option<usize>,
        view: TerminalView,
    ) -> ShellProjection {
        self.0.read(cursor, max_bytes, view)
    }

    /// Waits up to `timeout` (or `cancellation`) for bytes past `cursor` or EOF.
    /// Returns `true` when new data or EOF is available.
    pub async fn wait_output(
        &self,
        cursor: u64,
        timeout: Duration,
        cancellation: &Cancellation,
    ) -> bool {
        self.0.wait_output(cursor, timeout, cancellation).await
    }
}
