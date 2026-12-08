//! The buffers a stream is kept in: the bounded head, the rolling tail and the
//! merged view both pipes write into.

use crate::shell::redact::lossy;

#[derive(Clone, Debug)]
pub(crate) struct Captured {
    pub(crate) cap: usize,
    pub(crate) head: Vec<u8>,
    pub(crate) tail: RollingTail,
    pub(crate) total: usize,
    /// Whether anything the process wrote was left out of `head`.
    pub(crate) dropped: bool,
    /// Whether the reader ran to completion, including its closing marker.
    pub(crate) finished: bool,
    /// The read error that ended the stream, when one did.
    pub(crate) error: Option<String>,
}

impl Captured {
    pub(crate) fn new(cap: usize, tail_bytes: usize) -> Self {
        Self {
            cap,
            head: Vec::new(),
            tail: RollingTail::new(tail_bytes),
            total: 0,
            dropped: false,
            finished: false,
            error: None,
        }
    }

    /// Adds what one read produced, redacted, keeping at most `cap` bytes at
    /// the front and the last `tail_bytes` for the summary.
    pub(crate) fn push(&mut self, clean: &[u8]) {
        let room = self.cap.saturating_sub(self.head.len());
        if clean.len() > room {
            self.dropped = true;
        }
        let take = clean.len().min(room);
        if let Some(head) = clean.get(..take) {
            self.head.extend_from_slice(head);
        }
        self.tail.push(clean);
    }

    /// The text the summary reads: the whole head when nothing was cut, its
    /// head plus the rolling tail otherwise.
    pub(crate) fn retained(&self) -> String {
        let head = lossy(&self.head);
        if self.dropped {
            format!("{head}{}", self.tail.text())
        } else {
            head
        }
    }

    /// The last of what the process wrote, whatever the cap kept.
    pub(crate) fn last(&self) -> String {
        if self.dropped {
            self.tail.text()
        } else {
            lossy(&self.head)
        }
    }
}

/// The merged stream: both pipes, in the order the readers saw them.
#[derive(Clone, Debug)]
pub(crate) struct SharedCapture {
    pub(crate) cap: usize,
    pub(crate) bytes: Vec<u8>,
    pub(crate) tail: RollingTail,
    pub(crate) dropped: bool,
}

impl SharedCapture {
    pub(crate) fn new(cap: usize, tail_bytes: usize) -> Self {
        Self {
            cap,
            bytes: Vec::new(),
            tail: RollingTail::new(tail_bytes),
            dropped: false,
        }
    }

    pub(crate) fn push(&mut self, clean: &[u8]) {
        let room = self.cap.saturating_sub(self.bytes.len());
        if clean.len() > room {
            self.dropped = true;
        }
        let take = clean.len().min(room);
        if let Some(bytes) = clean.get(..take) {
            self.bytes.extend_from_slice(bytes);
        }
        self.tail.push(clean);
    }

    pub(crate) fn text(&self) -> String {
        lossy(&self.bytes)
    }

    pub(crate) fn retained(&self) -> String {
        let head = self.text();
        if self.dropped {
            format!("{head}{}", self.tail.text())
        } else {
            head
        }
    }

    pub(crate) fn last(&self) -> String {
        if self.dropped {
            self.tail.text()
        } else {
            self.text()
        }
    }
}

/// The last N bytes of a stream, kept for the summary even when the capture cap
/// has already filled up at the front.
#[derive(Clone, Debug)]
pub(crate) struct RollingTail {
    pub(crate) budget: usize,
    pub(crate) bytes: Vec<u8>,
}

impl RollingTail {
    pub(crate) fn new(budget: usize) -> Self {
        Self {
            budget,
            bytes: Vec::new(),
        }
    }

    pub(crate) fn push(&mut self, chunk: &[u8]) {
        if chunk.len() >= self.budget {
            self.bytes.clear();
            if let Some(kept) = chunk
                .len()
                .checked_sub(self.budget)
                .and_then(|start| chunk.get(start..))
            {
                self.bytes.extend_from_slice(kept);
            }
            return;
        }
        let overflow = self
            .bytes
            .len()
            .saturating_add(chunk.len())
            .saturating_sub(self.budget);
        if overflow > 0 {
            self.bytes.drain(..overflow);
        }
        self.bytes.extend_from_slice(chunk);
    }

    pub(crate) fn text(&self) -> String {
        lossy(&self.bytes)
    }
}
