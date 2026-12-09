//! A single-pass upload stream with a declared, checked byte count.
use std::pin::Pin;
use std::task::{Context, Poll};

use bytes::Bytes;
use futures_util::Stream;

use crate::{Error, Result};

/// A file stream for protocols that must announce a total length before
/// sending the first byte. Overruns and early EOF are errors, not a truncated
/// or padded successful upload.
pub struct SizedFileStream {
    bytes: norte_types::ByteStream<Error>,
    remaining: u64,
    finished: bool,
}

impl SizedFileStream {
    pub(super) fn new(bytes: norte_types::ByteStream<Error>, length: u64) -> Self {
        Self {
            bytes,
            remaining: length,
            finished: false,
        }
    }

    pub(super) fn remaining(&self) -> u64 {
        self.remaining
    }
}

impl Stream for SizedFileStream {
    type Item = Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.finished {
            return Poll::Ready(None);
        }
        let item = std::task::ready!(self.bytes.as_mut().poll_next(cx));
        let outcome = match item {
            Some(Ok(chunk)) => {
                if let Ok(length) = u64::try_from(chunk.len()) {
                    if let Some(remaining) = self.remaining.checked_sub(length) {
                        self.remaining = remaining;
                        return Poll::Ready(Some(Ok(chunk)));
                    }
                }
                Some(Err(Error::InvalidInput(
                    "file stream exceeded its declared length".to_owned(),
                )))
            }
            Some(Err(error)) => Some(Err(error)),
            None if self.remaining != 0 => Some(Err(Error::InvalidInput(
                "file stream ended before its declared length".to_owned(),
            ))),
            None => None,
        };
        self.finished = true;
        Poll::Ready(outcome)
    }
}
