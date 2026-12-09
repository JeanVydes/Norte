//! A stream wrapper that observes without changing anything.
//!
//! The invariant is the whole point: the instrumented stream yields exactly
//! the items of its source, in order, with the same errors and the same
//! backpressure. It polls the source only when it is polled, spawns nothing,
//! buffers nothing, and keeps a bounded observation instead of the content it
//! sees.
//!
//! The operation's context is attached for each poll of the source and dropped
//! before the poll returns, so a stream that opens a span lazily inside
//! `poll_next` sees the operation it belongs to, and no guard is ever held
//! across a suspension.
//!
//! Finalization happens exactly once: when the source ends, or when the wrapper
//! is dropped before that. An error yielded by the source is recorded as the
//! outcome but does not finalize the wrapper: a stream may keep yielding after
//! one, and transparency matters more than ending the span early. An early drop
//! is `Abandoned`, not a cancellation: nothing in the neutral contract tells a
//! user's cancel from a host that stopped reading, so the outcome says only
//! what is known.

use std::pin::Pin;
use std::task::{Context, Poll};

use futures_core::Stream;
use opentelemetry::Context as OtelContext;

use crate::state::{Observation, Outcome};

/// A stream observed by `observe` and finalized by `finish`.
///
/// Both closures run synchronously in the poll or the drop, never in a task of
/// their own, and cannot outlive the operation. The source is boxed, as every
/// stream Norte's ports hand out is, so the wrapper needs no projection and the
/// closures need not be `Unpin`.
pub struct InstrumentedStream<
    S: Stream + Unpin,
    O: FnMut(&mut Observation, &S::Item) + Unpin,
    F: FnOnce(&Observation) + Unpin,
> {
    inner: S,
    observation: Observation,
    observe: O,
    finish: Option<F>,
    context: Option<OtelContext>,
}

impl<
    S: Stream + Unpin,
    O: FnMut(&mut Observation, &S::Item) + Unpin,
    F: FnOnce(&Observation) + Unpin,
> InstrumentedStream<S, O, F>
{
    /// Wraps `inner`, observing each item with `observe` and reporting the
    /// final observation with `finish`.
    ///
    /// The observation starts now, and no context is attached around the
    /// polls: the default for a source that is not part of a larger operation.
    pub fn new(inner: S, observe: O, finish: F) -> Self {
        Self {
            inner,
            observation: Observation::start(),
            observe,
            finish: Some(finish),
            context: None,
        }
    }

    /// The same wrapper, continuing an observation that already started.
    ///
    /// The clock of `observation` is the operation's origin, so the durations
    /// it reports include everything that happened before the stream was
    /// handed back, such as the opening call.
    #[must_use]
    pub fn with_observation(mut self, observation: Observation) -> Self {
        self.observation = observation;
        self
    }

    /// The same wrapper, attaching `context` for each poll of the source.
    #[must_use]
    pub fn with_context(mut self, context: OtelContext) -> Self {
        self.context = Some(context);
        self
    }

    /// What has been observed so far.
    pub fn observation(&self) -> &Observation {
        &self.observation
    }
}

impl<S, O, F> Stream for InstrumentedStream<S, O, F>
where
    S: Stream + Unpin,
    O: FnMut(&mut Observation, &S::Item) + Unpin,
    F: FnOnce(&Observation) + Unpin,
{
    type Item = S::Item;

    fn poll_next(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = Pin::into_inner(self);
        // The guard lives for the poll of the source only: it is dropped
        // before a `Pending` or a `Ready` is returned, and before the
        // observation and finalization callbacks run, so those see the
        // caller's context and never one left attached.
        let polled = match &this.context {
            Some(operation) => {
                let guard = operation.clone().attach();
                let polled = Pin::new(&mut this.inner).poll_next(context);
                drop(guard);
                polled
            }
            None => Pin::new(&mut this.inner).poll_next(context),
        };
        match polled {
            Poll::Ready(Some(item)) => {
                (this.observe)(&mut this.observation, &item);
                Poll::Ready(Some(item))
            }
            Poll::Ready(None) => {
                // Normal exhaustion of the source: `Completed`, whatever the
                // source's own protocol says about a finish event, which this
                // wrapper does not re-validate.
                this.observation.finish(Outcome::Completed);
                if let Some(finish) = this.finish.take() {
                    finish(&this.observation);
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

// The bounds are the struct's own, repeated because a `Drop` impl may not
// require more than the type it is implemented for.
impl<S, O, F> Drop for InstrumentedStream<S, O, F>
where
    S: Stream + Unpin,
    O: FnMut(&mut Observation, &S::Item) + Unpin,
    F: FnOnce(&Observation) + Unpin,
{
    fn drop(&mut self) {
        if let Some(finish) = self.finish.take() {
            // A drop before the end is the only thing known here: it finalizes
            // the duration, and an outcome already recorded (a failure the
            // stream yielded) is kept as the first one.
            if self.observation.outcome_recorded() {
                self.observation.finalize();
            } else {
                self.observation.finish(Outcome::Abandoned);
            }
            finish(&self.observation);
        }
    }
}
