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
//! span context around the polls, so a `GenAI` span that called the transport
//! is the parent of the HTTP one.
//!
//! A response with a non-success status is not an error of Rust, but it is a
//! failure of the HTTP operation: the span and the metrics say so from the
//! status, independently of whether the transport returned `Ok` or `Err`.

use std::sync::Arc;

use norte_core::Error;
use norte_http::port::TransportFuture;
use norte_http::{HttpMethod, HttpRequest, HttpResponse, HttpTransport};
use opentelemetry::Context;
use opentelemetry::trace::{SpanKind, TraceContextExt, Tracer};

use crate::telemetry::Telemetry;

mod body;
mod measurement;
mod propagation;

pub use measurement::HttpMeasurement;
pub use propagation::Propagation;

use body::{Opening, observe_body};
use measurement::{Response, Started};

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
            let mut opening = Opening::new(started, span_context.clone(), self.telemetry.clone());

            // The request as the inner transport receives it: the host's, plus
            // the propagation headers only when enabled. The header map is a
            // per-request value, so nothing shared is modified.
            let request = match self.propagation {
                Propagation::Disabled => request,
                Propagation::TraceContext => {
                    let mut request = request;
                    propagation::inject(
                        &span_context,
                        &mut request.default_headers,
                        &mut request.headers,
                    )?;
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
                    opening.failed(&error);
                    return Err(error);
                }
            };
            let origin = opening.origin();
            let finish = opening.opened(Response {
                status: response.head.status,
                retries: response.head.retry_count,
                retry_after: response
                    .head
                    .header("retry-after")
                    .and_then(norte_http::parse_retry_after),
                request_id: response.head.request_id.clone(),
            });
            let observed = observe_body(response.body, span_context, finish, origin);
            Ok(HttpResponse {
                head: response.head,
                body: Box::pin(observed),
            })
        })
    }
}

/// The status classification of an HTTP response, as the HTTP convention
/// defines it for a client span: an error for a 4xx or a 5xx.
///
/// It is a classification, not a Norte error: a transport may hand back a
/// non-success response instead of failing, and the telemetry still has to say
/// the call was not a success.
pub(super) fn status_error(status: u16) -> Option<String> {
    match status {
        400..=599 => Some(status.to_string()),
        _ => None,
    }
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
        Some(kind) => measurement::provider_kind_name(kind),
        None => "other".to_owned(),
    }
}
