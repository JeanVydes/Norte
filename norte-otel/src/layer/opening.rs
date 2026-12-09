//! One inference operation being opened: the owner of its observation until a
//! stream exists.
//!
//! The continuation is a future, and a future may be dropped before it
//! answers: a cancelled turn, a timeout, a host that stopped waiting. Code
//! after an `.await` never runs then, so the observation and the span would be
//! lost if they were finalized there. This guard owns them instead: on a
//! successful opening it hands them to the stream wrapper, on a failure it
//! records the error, and on a drop before either it records the
//! cancellation. Exactly one of the three happens.

use norte_core::Error;
use opentelemetry::Context;

use super::attributes::OperationIdentity;
use super::end_span;
use crate::instruments::Instruments;
use crate::state::{Observation, Outcome};
use crate::telemetry::Telemetry;

/// The final closure the stream wrapper runs, once.
pub(super) type Finish = Box<dyn FnOnce(&Observation) + Send>;

/// An operation whose stream has not been handed back yet.
pub(super) struct Opening {
    observation: Option<Observation>,
    identity: OperationIdentity,
    span_context: Context,
    telemetry: Telemetry,
}

impl Opening {
    /// Starts owning the operation's observation.
    pub(super) fn new(
        observation: Observation,
        identity: OperationIdentity,
        span_context: Context,
        telemetry: Telemetry,
    ) -> Self {
        Self {
            observation: Some(observation),
            identity,
            span_context,
            telemetry,
        }
    }

    /// Records that the opening call failed, and ends the span with it.
    pub(super) fn failed(&mut self, error: &Error) {
        let Some(mut observation) = self.observation.take() else {
            return;
        };
        observation.finish(Outcome::OpenFailed(super::attributes::error_type(error)));
        end_span(&self.span_context, &observation);
        self.telemetry
            .instruments()
            .record(&self.identity, &observation);
    }

    /// Hands the observation to the stream, with the closure that ends the
    /// span and records the metrics when the stream does.
    pub(super) fn opened(&mut self) -> (Observation, Finish) {
        let observation = self.observation.take().unwrap_or_default();
        let span_context = self.span_context.clone();
        let identity = self.identity.clone();
        let telemetry = self.telemetry.clone();
        let finish: Finish = Box::new(move |observation: &Observation| {
            end_span(&span_context, observation);
            let instruments: &Instruments = telemetry.instruments();
            instruments.record(&identity, observation);
        });
        (observation, finish)
    }
}

impl Drop for Opening {
    fn drop(&mut self) {
        let Some(mut observation) = self.observation.take() else {
            return;
        };
        // Dropped while the opening was pending: the future was cancelled, not
        // failed, and nothing in the contract says who cancelled it.
        observation.finish(Outcome::OpenCancelled);
        end_span(&self.span_context, &observation);
        self.telemetry
            .instruments()
            .record(&self.identity, &observation);
    }
}
