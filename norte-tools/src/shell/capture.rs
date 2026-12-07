//! The bounded capture of a command's output: the head, the rolling tail and
//! the shared buffers the streams write into.

use super::{
    Arc, AsyncRead, AsyncReadExt, Mutex, READ_BUFFER, ShellRequest, ToolContext, ToolProgress,
    ToolStream, lock_or_recover, redact::lossy, redact_bytes,
};

#[derive(Clone, Debug)]
pub(super) struct Captured {
    pub(super) cap: usize,
    pub(super) head: Vec<u8>,
    pub(super) tail: RollingTail,
    pub(super) total: usize,
    /// Whether anything the process wrote was left out of `head`.
    pub(super) dropped: bool,
    /// Whether the reader ran to completion, including its closing marker.
    pub(super) finished: bool,
    /// The read error that ended the stream, when one did.
    pub(super) error: Option<String>,
}

impl Captured {
    pub(super) fn new(cap: usize, tail_bytes: usize) -> Self {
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
    pub(super) fn push(&mut self, clean: &[u8]) {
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
    pub(super) fn retained(&self) -> String {
        let head = lossy(&self.head);
        if self.dropped {
            format!("{head}{}", self.tail.text())
        } else {
            head
        }
    }

    /// The last of what the process wrote, whatever the cap kept.
    pub(super) fn last(&self) -> String {
        if self.dropped {
            self.tail.text()
        } else {
            lossy(&self.head)
        }
    }
}

/// The merged stream: both pipes, in the order the readers saw them.
#[derive(Clone, Debug)]
pub(super) struct SharedCapture {
    pub(super) cap: usize,
    pub(super) bytes: Vec<u8>,
    pub(super) tail: RollingTail,
    pub(super) dropped: bool,
}

impl SharedCapture {
    pub(super) fn new(cap: usize, tail_bytes: usize) -> Self {
        Self {
            cap,
            bytes: Vec::new(),
            tail: RollingTail::new(tail_bytes),
            dropped: false,
        }
    }

    pub(super) fn push(&mut self, clean: &[u8]) {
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

    pub(super) fn text(&self) -> String {
        lossy(&self.bytes)
    }

    pub(super) fn retained(&self) -> String {
        let head = self.text();
        if self.dropped {
            format!("{head}{}", self.tail.text())
        } else {
            head
        }
    }

    pub(super) fn last(&self) -> String {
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
pub(super) struct RollingTail {
    pub(super) budget: usize,
    pub(super) bytes: Vec<u8>,
}

impl RollingTail {
    pub(super) fn new(budget: usize) -> Self {
        Self {
            budget,
            bytes: Vec::new(),
        }
    }

    pub(super) fn push(&mut self, chunk: &[u8]) {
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

    pub(super) fn text(&self) -> String {
        lossy(&self.bytes)
    }
}

/// Which pipe a reader owns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StreamRole {
    Stdout,
    Stderr,
}

impl StreamRole {
    pub(super) fn stream(self) -> ToolStream {
        match self {
            Self::Stdout => ToolStream::Stdout,
            Self::Stderr => ToolStream::Stderr,
        }
    }
}

/// One reader per pipe: it redacts what it reads before any of it is kept,
/// streamed or counted, so a secret cannot slip out through a cap boundary, a
/// progress update or a truncation marker (FR-TOOL-BASH-6).
pub(super) struct StreamReader {
    pub(super) role: StreamRole,
    pub(super) context: ToolContext,
    pub(super) secrets: Arc<[String]>,
    pub(super) cap: usize,
    pub(super) merge: bool,
    pub(super) capture: Arc<Mutex<Captured>>,
    pub(super) shared: Option<Arc<Mutex<SharedCapture>>>,
}

impl StreamReader {
    pub(super) fn new(
        role: StreamRole,
        context: &ToolContext,
        secrets: &Arc<[String]>,
        cap: usize,
        merge: bool,
        capture: Arc<Mutex<Captured>>,
        shared: Option<Arc<Mutex<SharedCapture>>>,
    ) -> Self {
        Self {
            role,
            context: context.clone(),
            secrets: secrets.clone(),
            cap,
            merge,
            capture,
            shared,
        }
    }

    /// The stream progress and the closing marker go to.
    pub(super) fn emitted(&self) -> ToolStream {
        if self.merge {
            ToolStream::Stdout
        } else {
            self.role.stream()
        }
    }

    pub(super) async fn run<R>(self, pipe: Option<R>)
    where
        R: AsyncRead + Unpin + Send + 'static,
    {
        let Some(mut pipe) = pipe else {
            self.close();
            return;
        };
        let mut redactor = Redactor::new(self.secrets.clone());
        let mut buffer = vec![0u8; READ_BUFFER];
        let mut sent = 0usize;
        loop {
            match pipe.read(&mut buffer).await {
                Ok(0) => break,
                Ok(read) => {
                    {
                        let mut capture = lock_or_recover(&self.capture);
                        capture.total = capture.total.saturating_add(read);
                    }
                    let clean = buffer
                        .get(..read)
                        .map_or_else(Vec::new, |read| redactor.feed(read));
                    self.keep(&clean, &mut sent);
                }
                Err(error) => {
                    lock_or_recover(&self.capture).error = Some(error.to_string());
                    break;
                }
            }
        }
        let rest = redactor.finish();
        self.keep(&rest, &mut sent);
        self.close();
    }

    /// Files what came out of the redactor, under the cap, and streams it on
    /// until the cap has been reached.
    pub(super) fn keep(&self, clean: &[u8], sent: &mut usize) {
        if clean.is_empty() {
            return;
        }
        lock_or_recover(&self.capture).push(clean);
        if let Some(shared) = &self.shared {
            lock_or_recover(shared).push(clean);
        }
        let budget = self.cap.saturating_sub(*sent);
        if budget > 0 {
            let take = budget.min(clean.len());
            let progress = ToolProgress {
                stream: self.emitted(),
                bytes: clean.get(..take).unwrap_or_default().to_vec(),
                last: false,
            };
            self.context.emit(progress);
            *sent = sent.saturating_add(take);
        }
    }

    pub(super) fn close(&self) {
        lock_or_recover(&self.capture).finished = true;
        if !self.merge || self.role == StreamRole::Stdout {
            let progress = ToolProgress {
                stream: self.emitted(),
                bytes: Vec::new(),
                last: true,
            };
            self.context.emit(progress);
        }
    }
}

/// Holds back the tail of what it is given until no secret can still be
/// completed by a later byte, so redaction never depends on where a read
/// happened to split the stream.
pub(super) struct Redactor {
    pub(super) secrets: Arc<[String]>,
    pub(super) hold: Vec<u8>,
    /// One less than the longest secret: the most bytes of a secret that can
    /// still be outstanding across a chunk boundary.
    pub(super) hold_limit: usize,
}

impl Redactor {
    pub(super) fn new(secrets: Arc<[String]>) -> Self {
        let hold_limit = secrets
            .iter()
            .map(String::len)
            .max()
            .map_or(0, |longest| longest.saturating_sub(1));
        Self {
            secrets,
            hold: Vec::new(),
            hold_limit,
        }
    }

    /// Returns everything that is safe to hand on: old enough that no secret
    /// starting inside it can still be completed by the next chunk.
    pub(super) fn feed(&mut self, chunk: &[u8]) -> Vec<u8> {
        let mut buffer = std::mem::take(&mut self.hold);
        buffer.extend_from_slice(chunk);
        let mut clean = redact_bytes(&buffer, &self.secrets);
        let keep = self.hold_limit.min(clean.len());
        let emit = clean.len().saturating_sub(keep);
        self.hold = clean.split_off(emit);
        clean
    }

    /// The pending tail, redacted, at end of stream.
    pub(super) fn finish(&mut self) -> Vec<u8> {
        let mut clean = redact_bytes(&std::mem::take(&mut self.hold), &self.secrets);
        self.hold.clear();
        std::mem::take(&mut clean)
    }
}

/// What one result carries, after the streams are read.
pub(super) struct Decoded {
    pub(super) stdout: String,
    pub(super) stderr: String,
    pub(super) truncated: bool,
    pub(super) summary: Option<String>,
    pub(super) bytes_read: usize,
}

/// The inputs of [`crate::shell::decode::decode`].
pub(super) struct Decode<'a> {
    pub(super) request: &'a ShellRequest,
    pub(super) stdout: &'a Captured,
    pub(super) stderr: &'a Captured,
    /// The merged streams, when the request asked for them.
    pub(super) merged: Option<&'a SharedCapture>,
    pub(super) cap: usize,
    pub(super) budget: usize,
}
