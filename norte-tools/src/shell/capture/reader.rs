//! The readers that own a pipe: the role, the reader itself and the redactor
//! that holds back a secret split across reads.

use std::sync::{Arc, Mutex};

use norte_core::sync::lock_or_recover;
use norte_core::{ToolContext, ToolProgress, ToolStream};
use tokio::io::{AsyncRead, AsyncReadExt};

use super::super::{Captured, SharedCapture};
use crate::shell::redact_bytes;

/// How much one read from a pipe asks for.
const READ_BUFFER: usize = 8192;

/// Which pipe a reader owns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StreamRole {
    Stdout,
    Stderr,
}

impl StreamRole {
    pub(crate) fn stream(self) -> ToolStream {
        match self {
            Self::Stdout => ToolStream::Stdout,
            Self::Stderr => ToolStream::Stderr,
        }
    }
}

/// One reader per pipe: it redacts what it reads before any of it is kept,
/// streamed or counted, so a secret cannot slip out through a cap boundary, a
/// progress update or a truncation marker (FR-TOOL-BASH-6).
pub(crate) struct StreamReader {
    pub(crate) role: StreamRole,
    pub(crate) context: ToolContext,
    pub(crate) secrets: Arc<[String]>,
    pub(crate) cap: usize,
    pub(crate) merge: bool,
    pub(crate) capture: Arc<Mutex<Captured>>,
    pub(crate) shared: Option<Arc<Mutex<SharedCapture>>>,
}

impl StreamReader {
    pub(crate) fn new(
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
    pub(crate) fn emitted(&self) -> ToolStream {
        if self.merge {
            ToolStream::Stdout
        } else {
            self.role.stream()
        }
    }

    pub(crate) async fn run<R>(self, pipe: Option<R>)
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
    pub(crate) fn keep(&self, clean: &[u8], sent: &mut usize) {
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

    pub(crate) fn close(&self) {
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
pub(crate) struct Redactor {
    secrets: Arc<[String]>,
    hold: Vec<u8>,
    /// One less than the longest secret: the most bytes of a secret that can
    /// still be outstanding across a chunk boundary.
    hold_limit: usize,
}

impl Redactor {
    pub(crate) fn new(secrets: Arc<[String]>) -> Self {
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
    pub(crate) fn feed(&mut self, chunk: &[u8]) -> Vec<u8> {
        let mut buffer = std::mem::take(&mut self.hold);
        buffer.extend_from_slice(chunk);
        let mut clean = redact_bytes(&buffer, &self.secrets);
        let keep = self.hold_limit.min(clean.len());
        let emit = clean.len().saturating_sub(keep);
        self.hold = clean.split_off(emit);
        clean
    }

    /// The pending tail, redacted, at end of stream.
    pub(crate) fn finish(&mut self) -> Vec<u8> {
        let mut clean = redact_bytes(&std::mem::take(&mut self.hold), &self.secrets);
        self.hold.clear();
        std::mem::take(&mut clean)
    }
}
