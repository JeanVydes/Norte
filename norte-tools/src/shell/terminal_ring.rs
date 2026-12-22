//! Bounded byte ring buffer tracking absolute offsets for gap-detecting reads.

use std::collections::VecDeque;

/// Bounded byte buffer tracking absolute byte offsets for gap-detecting reads.
pub(super) struct CursorRing {
    pub(super) bytes: VecDeque<u8>,
    cap: usize,
    pub(super) base_offset: u64,
    pub(super) total_bytes: u64,
}

impl CursorRing {
    pub(super) fn new(cap: usize) -> Self {
        Self {
            bytes: VecDeque::new(),
            cap,
            base_offset: 0,
            total_bytes: 0,
        }
    }

    pub(super) fn push(&mut self, chunk: &[u8]) {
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

    pub(super) fn read_from(&self, cursor: u64, max_bytes: usize) -> (Vec<u8>, u64, bool) {
        let gap = cursor < self.base_offset;
        let start_abs = if gap { self.base_offset } else { cursor };
        // C8.1-R06: never advance the cursor past unread bytes when max_bytes == 0.
        if max_bytes == 0 {
            return (Vec::new(), start_abs, gap);
        }
        if start_abs >= self.total_bytes {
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

/// Truncates `text` to at most `max_bytes` on a UTF-8 char boundary.
pub(super) fn truncate_utf8(text: String, max_bytes: usize) -> (String, bool) {
    if text.len() <= max_bytes {
        return (text, false);
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    (text.get(..end).unwrap_or_default().to_owned(), true)
}

/// Snapshot of the last visible terminal grid retained after `vt100::Parser`
/// scrollback is released on process exit (`C8.1-R03`).
pub(super) struct FrozenScreen {
    pub(super) contents: String,
    pub(super) rows: u16,
    pub(super) cols: u16,
    pub(super) cursor_row: u16,
    pub(super) cursor_col: u16,
    pub(super) alternate_screen: bool,
}

impl FrozenScreen {
    pub(super) fn from_parser(parser: &vt100::Parser) -> Self {
        let screen = parser.screen();
        let (rows, cols) = screen.size();
        let (cursor_row, cursor_col) = screen.cursor_position();
        Self {
            contents: screen.contents(),
            rows: rows.get(),
            cols: cols.get(),
            cursor_row,
            cursor_col,
            alternate_screen: screen.alternate_screen(),
        }
    }

    pub(super) fn to_projection(
        &self,
        limit: usize,
        next_cursor: u64,
        gap: bool,
        eof: bool,
        interrupted: bool,
    ) -> super::pty_types::ShellProjection {
        let (contents, truncated) = truncate_utf8(self.contents.clone(), limit);
        super::pty_types::ShellProjection::Screen {
            contents,
            rows: self.rows,
            cols: self.cols,
            cursor_row: self.cursor_row,
            cursor_col: self.cursor_col,
            alternate_screen: self.alternate_screen,
            truncated,
            next_cursor,
            gap,
            eof,
            interrupted,
        }
    }
}
