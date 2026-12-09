//! A stream wrapper that observes without changing anything.
//!
//! The invariant is the whole point: the instrumented stream yields exactly
//! the items of its source, in order, with the same errors and the same
//! backpressure. It polls the source only when it is polled, spawns nothing,
//! buffers nothing, and keeps a constant-size observation instead of the
//! content it sees.
//!
//! Finalization happens exactly once: when the source ends, when it fails, or
//! when the wrapper is dropped before either. An early drop is `Abandoned`,
//! not a cancellation: nothing in the neutral contract tells a user's cancel
//! from a host that stopped reading, so the outcome says only what is known.

use std::pin::Pin;
use std::task::{Context, Poll};

use futures_core::Stream;

use crate::state::{Observation, Outcome};

/// A stream observed by `observe` and finalized by `finish`.
///
/// Both closures run synchronously in the poll or the drop, never in a task of
/// their own, so they inherit the context the caller is in and cannot outlive
/// the operation. The source is `Unpin`, which both `ModelStream` and
/// `BodyStream` are (they are boxed), so the wrapper needs no projection.
pub struct InstrumentedStream<
    S: Stream + Unpin,
    O: FnMut(&mut Observation, &S::Item),
    F: FnOnce(&Observation),
> {
    inner: S,
    observation: Observation,
    observe: O,
    finish: Option<F>,
}

impl<S: Stream + Unpin, O: FnMut(&mut Observation, &S::Item), F: FnOnce(&Observation)>
    InstrumentedStream<S, O, F>
{
    /// Wraps `inner`, observing each item with `observe` and reporting the
    /// final observation with `finish`.
    ///
    /// `observe` and `finish` are only ever called from the stream's own
    /// [`Stream`] and [`Drop`] implementations, so the bounds they need are
    /// required there and not here.
    pub fn new(inner: S, observe: O, finish: F) -> Self {
        Self {
            inner,
            observation: Observation::start(),
            observe,
            finish: Some(finish),
        }
    }

    /// What has been observed so far.
    pub fn observation(&self) -> &Observation {
        &self.observation
    }
}

impl<S, O, F> Stream for InstrumentedStream<S, O, F>
where
    S: Stream + Unpin,
    O: Unpin,
    F: Unpin,
    O: FnMut(&mut Observation, &S::Item),
    F: FnOnce(&Observation),
{
    type Item = S::Item;

    fn poll_next(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        // The source is `Unpin` and the closures are only moved, never pinned,
        // so the wrapper can be unpinned even when a closure is not `Unpin`.
        let this = Pin::into_inner(self);
        match Pin::new(&mut this.inner).poll_next(context) {
            Poll::Ready(Some(item)) => {
                (this.observe)(&mut this.observation, &item);
                Poll::Ready(Some(item))
            }
            Poll::Ready(None) => {
                this.observation.finish(Outcome::Completed);
                if let Some(finish) = this.finish.take() {
                    (finish)(&this.observation);
                }
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl<S, O, F> Drop for InstrumentedStream<S, O, F>
where
    O: FnMut(&mut Observation, &S::Item),
    S: Stream + Unpin,
    F: FnOnce(&Observation),
{
    fn drop(&mut self) {
        // The observation of a stream dropped mid-way keeps whatever it had:
        // the outcome is the one recorded, or `Abandoned`.
        if let Some(finish) = self.finish.take() {
            finish(&self.observation);
        }
    }
}
