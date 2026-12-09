//! The `HttpTransport` decorator: one logical transport operation, observed.
//!
//! The port returns the head and a streaming body, so the span covers the whole
//! observed lifecycle: opening the response, the first body chunk, and the end
//! of the body (or its abandonment). It is one span per *logical* operation, not
//! per connection attempt: the transport may retry inside `send`, and this
//! decorator has no way to see those attempts, so it never claims to. The retry
//! count the head reports is recorded as what it is.
//!
//! It never changes the request or the response: the same `HttpRequest` goes to
//! the inner transport (with propagation headers only when the host enabled
//! them), and the body is handed on item by item. The one thing it adds is the
//! span context around the polls, so a GenAI span that called the transport is
//! the parent of the HTTP one.

use std::sync::Arc;

use bytes::Bytes;
use norte_core::{Error, Result};
use norte_http::port::TransportFuture;
use norte_http::{BodyStream, HttpMethod, HttpRequest, HttpResponse, HttpTransport};
use opentelemetry::trace::{SpanKind, Status, TraceContextExt, Tracer};
use opentelemetry::{Context, KeyValue};

use crate::semconv::{ERROR_TYPE, http};
use crate::state::{Observation, Outcome};
use crate::stream::InstrumentedStream;
use crate::telemetry::Telemetry;

mod measurement;
mod propagation;

pub use measurement::HttpMeasurement;
pub use propagation::Propagation;

use measurement::Started;

/// A transport that records one span and the HTTP metrics of each call.
///
/// It is independent of the model layer: a host may install it alone, with any
/// adapter, because what it observes is the port and not a wire.
pub struct OtelTransport {
    inner: Arc<dyn HttpTransport>,
    telemetry: Telemetry,
    propagation: Propagation,
}

impl std::fmt::Debug for OtelTransport {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OtelTransport")
            .field("telemetry", &self.telemetry)
            .field("propagation", &self.propagation)
            .finish_non_exhaustive()
    }
}

impl OtelTransport {
    /// A decorator over `inner`, recording under `telemetry` and propagating
    /// nothing.
    #[must_use]
    pub fn new(inner: Arc<dyn HttpTransport>, telemetry: Telemetry) -> Self {
        Self {
            inner,
            telemetry,
            propagation: Propagation::Disabled,
        }
    }

    /// The same decorator, injecting `W3C` trace context into the request when
    /// the host enables it.
    #[must_use]
    pub fn with_propagation(mut self, propagation: Propagation) -> Self {
        self.propagation = propagation;
        self
    }
}

impl HttpTransport for OtelTransport {
    fn send(&self, request: HttpRequest) -> TransportFuture<'_> {
        Box::pin(async move {
            let started = Started::of(&request);
            let tracer = self.telemetry.tracer();
            let parent = Context::current();
            let span = tracer
                .span_builder(started.method)
                .with_kind(SpanKind::Client)
                .with_attributes(started.span_attributes())
                .start_with_context(tracer, &parent);
            let span_context = parent.with_span(span);

            // The request as the inner transport receives it: the host's, plus
            // the propagation headers only when enabled. The profile is a
            // per-request clone, so nothing shared is modified.
            let request = match self.propagation {
                Propagation::Disabled => request,
                Propagation::TraceContext => {
                    let mut request = request;
                    propagation::inject(&span_context, &mut request.profile.headers);
                    request
                }
            };
            let inner = Arc::clone(&self.inner);
            let opened = {
                use opentelemetry::context::FutureExt as _;
                inner.send(request).with_context(span_context.clone()).await
            };
            let response = match opened {
                Ok(response) => response,
                Err(error) => {
                    let kind = error_kind(&error);
                    let span = span_context.span();
                    span.set_status(Status::error(kind.clone()));
                    span.set_attribute(KeyValue::new(ERROR_TYPE, kind.clone()));
                    span.end();
                    let measurement = started.failed(&error, &kind);
                    self.telemetry.instruments().record_http(&measurement);
                    return Err(error);
                }
            };
            let measurement = started.opened(
                response.head.status,
                response.head.retry_count,
                response.head.request_id.clone(),
            );
            let observed = observe_body(
                response.body,
                span_context,
                self.telemetry.clone(),
                measurement,
            );
            Ok(HttpResponse {
                head: response.head,
                body: Box::pin(observed),
            })
        })
    }
}

/// Wraps the body so the span ends when it does, with the bytes it delivered.
fn observe_body(
    body: BodyStream,
    span_context: Context,
    telemetry: Telemetry,
    started: Started,
) -> impl futures_core::Stream<Item = Result<Bytes>> + Send {
    InstrumentedStream::new(
        body,
        |observation: &mut Observation, item: &Result<Bytes>| match item {
            Ok(bytes) => observation.bytes(bytes.len()),
            Err(error) => observation.finish(Outcome::Failed(error_kind(error))),
        },
        move |observation: &Observation| {
            let span = span_context.span();
            span.set_attribute(KeyValue::new(
                http::RESPONSE_STATUS_CODE,
                i64::from(started.status.unwrap_or(0)),
            ));
            if let Some(id) = &started.request_id {
                span.set_attribute(KeyValue::new(http::REQUEST_ID, id.clone()));
            }
            span.set_attribute(KeyValue::new(
                http::TRANSPORT_RETRIES,
                i64::from(started.retries),
            ));
            if let Some(error) = observation.outcome().error_type() {
                span.set_status(Status::error(error.to_owned()));
                span.set_attribute(KeyValue::new(ERROR_TYPE, error.to_owned()));
            }
            span.end();
            let measurement = started.measured(observation);
            telemetry.instruments().record_http(&measurement);
        },
    )
}

/// The method as the convention spells it.
pub(super) fn method_name(method: HttpMethod) -> &'static str {
    match method {
        HttpMethod::Get => "GET",
        HttpMethod::Post => "POST",
        HttpMethod::Put => "PUT",
        HttpMethod::Patch => "PATCH",
        HttpMethod::Delete => "DELETE",
    }
}

/// The bounded error classification of a failure.
#[must_use]
pub fn error_kind(error: &Error) -> String {
    match error.provider_kind() {
        Some(kind) => format!("{kind:?}").to_lowercase(),
        None => "other".to_owned(),
    }
}
