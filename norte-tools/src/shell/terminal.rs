//! Canonical bounded cursor ring buffer and virtual `vt100` screen state.

use std::collections::VecDeque;
use std::num::NonZeroU16;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use norte_core::Cancellation;
use norte_core::sync::lock_or_recover;
use tokio::sync::Notify;

use super::pty_types::{PtySize, ShellProjection, TerminalView};
use super::redact::lossy;

/// Bounded byte buffer tracking absolute byte offsets for gap-detecting reads.
struct CursorRing {
    bytes: VecDeque<u8>,
    cap: usize,
    base_offset: u64,
    total_bytes: u64,
}

impl CursorRing {
    fn new(cap: usize) -> Self {
        Self {
            bytes: VecDeque::new(),
            cap,
            base_offset: 0,
            total_bytes: 0,
        }
    }

    fn push(&mut self, chunk: &[u8]) {
        if self.cap == 0 {
            self.total_bytes = self.total_bytes.saturating_add(chunk.len() as u64);
            self.base_offset = self.total_bytes;
            return;
        }
        let overflow = self
            .bytes
            .len()
            .saturating_add(chunk.len())
            .saturating_sub(self.cap);
        if overflow > 0 {
            let drop_from_ring = overflow.min(self.bytes.len());
            self.bytes.drain(..drop_from_ring);
            self.base_offset = self.base_offset.saturating_add(drop_from_ring as u64);
        }
        if chunk.len() >= self.cap {
            let skip = chunk.len().saturating_sub(self.cap);
            self.bytes.clear();
            if let Some(kept) = chunk.get(skip..) {
                self.bytes.extend(kept.iter().copied());
            }
            self.total_bytes = self.total_bytes.saturating_add(chunk.len() as u64);
            self.base_offset = self.total_bytes.saturating_sub(self.bytes.len() as u64);
            return;
        }
        self.bytes.extend(chunk.iter().copied());
        self.total_bytes = self.total_bytes.saturating_add(chunk.len() as u64);
    }

    fn read_from(&self, cursor: u64, max_bytes: usize) -> (Vec<u8>, u64, bool) {
        let gap = cursor < self.base_offset;
        let start_abs = if gap { self.base_offset } else { cursor };
        if start_abs >= self.total_bytes || max_bytes == 0 {
            return (Vec::new(), self.total_bytes, gap);
        }
        let rel = usize::try_from(start_abs.saturating_sub(self.base_offset)).unwrap_or(usize::MAX);
        let available = self.bytes.len().saturating_sub(rel);
        let take = available.min(max_bytes);
        let data: Vec<u8> = self.bytes.iter().skip(rel).take(take).copied().collect();
        let next = start_abs.saturating_add(data.len() as u64);
        (data, next, gap)
    }
}

struct TerminalInner {
    ring: CursorRing,
    parser: Option<vt100::Parser>,
    eof: bool,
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
        let parser = pty_screen.map(|(size, scrollback)| {
            let rows = NonZeroU16::new(size.rows.max(1)).unwrap_or(NonZeroU16::MIN);
            let cols = NonZeroU16::new(size.cols.max(1)).unwrap_or(NonZeroU16::MIN);
            vt100::Parser::new(rows, cols, scrollback)
        });
        Arc::new(Self {
            inner: Mutex::new(TerminalInner {
                ring: CursorRing::new(cap),
                parser,
                eof: false,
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

    pub(super) fn mark_eof(&self) {
        lock_or_recover(&self.inner).eof = true;
        self.updated.notify_waiters();
    }

    pub(super) fn retained_bytes(&self) -> usize {
        let inner = lock_or_recover(&self.inner);
        let screen_bytes = inner.parser.as_ref().map_or(0, |parser| {
            let (rows, cols) = parser.screen().size();
            usize::from(rows.get())
                .saturating_mul(usize::from(cols.get()))
                .saturating_mul(4)
        });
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
        let eof = inner.eof;
        match view {
            TerminalView::Raw => {
                let (bytes, next_cursor, gap) = inner.ring.read_from(cursor, limit);
                ShellProjection::Raw {
                    bytes,
                    next_cursor,
                    gap,
                    eof,
                }
            }
            TerminalView::Text => {
                let (bytes, next_cursor, gap) = inner.ring.read_from(cursor, limit);
                ShellProjection::Text {
                    text: lossy(&bytes),
                    next_cursor,
                    gap,
                    eof,
                }
            }
            TerminalView::Screen => {
                let gap = cursor < inner.ring.base_offset;
                let next_cursor = inner.ring.total_bytes;
                if let Some(parser) = inner.parser.as_ref() {
                    let screen = parser.screen();
                    let (rows, cols) = screen.size();
                    let (cursor_row, cursor_col) = screen.cursor_position();
                    ShellProjection::Screen {
                        contents: screen.contents(),
                        rows: rows.get(),
                        cols: cols.get(),
                        cursor_row,
                        cursor_col,
                        alternate_screen: screen.alternate_screen(),
                        next_cursor,
                        gap,
                        eof,
                    }
                } else {
                    let (bytes, _, _) = inner.ring.read_from(cursor, limit);
                    ShellProjection::Text {
                        text: lossy(&bytes),
                        next_cursor,
                        gap,
                        eof,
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

    /// Returns an approximate byte footprint for retained ring and screen state.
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
