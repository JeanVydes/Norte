//! The body of one HTTP response, observed: its bytes, its first non-empty
//! chunk, and the end of the operation when it ends.

use bytes::Bytes;
use norte_core::{Error, Result};
use norte_http::BodyStream;
use opentelemetry::trace::{Status, TraceContextExt};
use opentelemetry::{Context, KeyValue};

use crate::semconv::{ERROR_TYPE, http, norte};
use crate::state::Observation;
use crate::stream::InstrumentedStream;
use crate::telemetry::Telemetry;
use crate::transport::error_kind;
use crate::transport::measurement::{HttpOutcome, Response, Started, error_status};
use crate::transport::status_error;

/// Wraps the body so the span ends when it does, with the bytes it delivered.
pub(super) fn observe_body(
    body: BodyStream,
    span_context: Context,
    finish: Finish,
    origin: web_time::Instant,
) -> impl futures_core::Stream<Item = Result<Bytes>> + Send {
    InstrumentedStream::new(
        body,
        |observation: &mut Observation, item: &Result<Bytes>| match item {
            Ok(bytes) => observation.bytes(bytes.len()),
            Err(error) => observation.mark_failed(error_kind(error)),
        },
        finish,
    )
    // The body's clock is the operation's, not the body wrapper's: the time
    // to the first chunk counts the send and the headers before it.
    .with_observation(Observation::since(origin))
    .with_context(span_context)
}

/// The final closure of one HTTP body.
pub(super) type Finish = Box<dyn FnOnce(&Observation) + Send>;

/// One HTTP operation being opened: its measurement and span, owned until the
/// body exists.
///
/// Dropping it before the response arrives (a cancelled send) records what was
/// measured so far, so a cancelled operation is neither lost nor reported as
/// one that saw headers it never saw.
pub(super) struct Opening {
    started: Option<Started>,
    span_context: Context,
    telemetry: Telemetry,
}

impl Opening {
    pub(super) fn new(started: Started, span_context: Context, telemetry: Telemetry) -> Self {
        Self {
            started: Some(started),
            span_context,
            telemetry,
        }
    }

    /// When this operation started, which the body's clock also uses.
    pub(super) fn origin(&self) -> web_time::Instant {
        self.started
            .as_ref()
            .map_or_else(web_time::Instant::now, Started::origin)
    }

    /// Records the failure of the opening call, and ends the span with it.
    pub(super) fn failed(&mut self, error: &Error) {
        let Some(started) = self.started.take() else {
            return;
        };
        let kind = error_kind(error);
        let span = self.span_context.span();
        span.set_attribute(KeyValue::new(ERROR_TYPE, kind.clone()));
        if let Some(status) = error_status(error) {
            span.set_attribute(KeyValue::new(http::RESPONSE_STATUS_CODE, i64::from(status)));
        }
        if let Some(retry_after) = error.retry_after() {
            span.set_attribute(KeyValue::new(http::RETRY_AFTER, retry_after.as_secs_f64()));
        }
        if let Error::Provider(provider) = error {
            if let Some(id) = provider
                .extensions
                .get("request_id")
                .and_then(|value| value.as_str())
            {
                span.set_attribute(KeyValue::new(http::REQUEST_ID, id.to_owned()));
            }
            if provider.transport_retries > 0 {
                span.set_attribute(KeyValue::new(
                    norte::HTTP_TRANSPORT_RETRIES,
                    i64::from(provider.transport_retries),
                ));
            }
        }
        span.set_attribute(KeyValue::new(norte::OUTCOME, HttpOutcome::Failed.as_str()));
        span.set_status(Status::error(String::new()));
        span.end();
        let measurement = started.failed(error, &kind);
        self.telemetry.instruments().record_http(&measurement);
    }

    /// Hands the measurement and the span to the body's wrapper, and gives up
    /// the ownership of the operation: what is left to do happens with the
    /// body.
    pub(super) fn opened(&mut self, response: Response) -> Finish {
        // Taken exactly once: `opened` is called once per operation, and the
        // guard's drop does nothing afterwards.
        let Some(started) = self.started.take() else {
            return Box::new(|_: &Observation| {});
        };
        let started = started.opened(response);
        let span_context = self.span_context.clone();
        let telemetry = self.telemetry.clone();
        let finish: Finish = Box::new(move |observation: &Observation| {
            let span = span_context.span();
            if let Some(status) = started.status {
                span.set_attribute(KeyValue::new(http::RESPONSE_STATUS_CODE, i64::from(status)));
                if let Some(error) = status_error(status) {
                    span.set_attribute(KeyValue::new(ERROR_TYPE, error));
                    span.set_status(Status::error(String::new()));
                }
            }
            if let Some(id) = &started.request_id {
                span.set_attribute(KeyValue::new(http::REQUEST_ID, id.clone()));
            }
            if started.retries > 0 {
                // The port reports how many connection retries the transport
                // performed inside one logical operation, not the ordinal of
                // an individual attempt, so it is Norte's own count and not
                // the convention's per-attempt `http.request.resend_count`.
                span.set_attribute(KeyValue::new(
                    norte::HTTP_TRANSPORT_RETRIES,
                    i64::from(started.retries),
                ));
            }
            if let Some(retry_after) = started.retry_after {
                span.set_attribute(KeyValue::new(http::RETRY_AFTER, retry_after.as_secs_f64()));
            }
            if let Some(error) = observation.outcome().error_type() {
                span.set_attribute(KeyValue::new(ERROR_TYPE, error.to_owned()));
                span.set_status(Status::error(String::new()));
            }
            let measurement = started.measured(observation);
            span.set_attribute(KeyValue::new(norte::OUTCOME, measurement.outcome.as_str()));
            span.end();
            telemetry.instruments().record_http(&measurement);
        });
        finish
    }
}

impl Drop for Opening {
    fn drop(&mut self) {
        // Dropped while the send was pending: the operation was cancelled, and
        // the measurement records what had happened (nothing beyond the send).
        let Some(started) = self.started.take() else {
            return;
        };
        let span = self.span_context.span();
        let measurement = started.cancelled();
        span.set_attribute(KeyValue::new(norte::OUTCOME, measurement.outcome.as_str()));
        span.end();
        self.telemetry.instruments().record_http(&measurement);
    }
}
