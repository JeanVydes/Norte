//! The `Layer` implementation: one inference operation, its span and its
//! metrics.
//!
//! It wraps the continuation and returns its stream with the same contents,
//! observed. The span stays open until the stream ends because `Norte` reports
//! usage and metadata *after* `Finish`: ending at the finish event would lose
//! the counters that arrive after it. What ends it is the end of the stream, its
//! error, or its abandonment, exactly once.
//!
//! The operation starts before the continuation is called, not when it
//! answers: the time a provider spends before its first byte is part of the
//! operation, and it is what the duration and time-to-first-chunk measure.
//!
//! Telemetry never becomes a failure of inference: an exporter's error is not
//! turned into a model error, and nothing here waits on one.

use norte_core::{Continuation, Layer, LayerContext, ModelRequest, ModelStream, Result};
use opentelemetry::trace::{SpanKind, TraceContextExt, Tracer};
use opentelemetry::{Context, KeyValue};

use crate::semconv::{ERROR_TYPE, gen_ai};
use crate::state::Observation;
use crate::stream::InstrumentedStream;
use crate::telemetry::Telemetry;
use attributes::{error_type, parameter_attributes, reasoning_attributes, span_name, status};
use opening::Opening;

mod attributes;
mod opening;

pub use attributes::OperationIdentity;

/// A layer that records one `GenAI` inference span and its metrics.
///
/// It composes with any `LayerStack`: appending it outermost observes the
/// whole logical call, retries of an inner layer included, while placing it
/// inside a retry layer observes each attempt separately. It does not change
/// what the stack does, so its position changes what is observed and never
/// what is sent.
pub struct OtelLayer {
    telemetry: Telemetry,
    operation: &'static str,
}

impl std::fmt::Debug for OtelLayer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OtelLayer")
            .field("telemetry", &self.telemetry)
            .field("operation", &self.operation)
            .finish()
    }
}

impl OtelLayer {
    /// A layer recording under `telemetry`, as the `chat` operation.
    #[must_use]
    pub fn new(telemetry: Telemetry) -> Self {
        Self {
            telemetry,
            operation: "chat",
        }
    }

    /// The same layer, naming the operation the convention should see.
    #[must_use]
    pub fn with_operation(mut self, operation: &'static str) -> Self {
        self.operation = operation;
        self
    }
}

#[async_trait::async_trait]
impl Layer for OtelLayer {
    fn name(&self) -> &'static str {
        "otel"
    }

    async fn wrap(
        &self,
        context: &LayerContext,
        request: ModelRequest,
        next: &dyn Continuation,
    ) -> Result<ModelStream> {
        let identity = OperationIdentity::of(&request, self.telemetry.config(), self.operation);
        let mut attributes = identity.span_attributes();
        attributes.extend(parameter_attributes(&request, None));
        if self.telemetry.config().session_id {
            attributes.push(KeyValue::new(
                gen_ai::CONVERSATION_ID,
                context.correlation.to_string(),
            ));
        }
        if let Some(level) = reasoning_attributes(&request) {
            attributes.push(level);
        }
        let tracer = self.telemetry.tracer();
        let parent = Context::current();
        let span = tracer
            .span_builder(span_name(self.operation, Some(&request.model)))
            .with_kind(SpanKind::Client)
            .with_attributes(attributes)
            .start_with_context(tracer, &parent);
        let span_context = parent.with_span(span);
        let mut opening = Opening::new(
            Observation::start(),
            identity.clone(),
            span_context.clone(),
            self.telemetry.clone(),
        );

        // The continuation runs inside the span's context, attached for the
        // poll of this future only, never held across the await.
        let opened = {
            use opentelemetry::context::FutureExt as _;
            next.call(context, request)
                .with_context(span_context.clone())
                .await
        };
        let stream = match opened {
            Ok(stream) => stream,
            Err(error) => {
                opening.failed(&error);
                return Err(error);
            }
        };
        let (observation, finish) = opening.opened();
        let event_attributes = identity.event_attributes();
        let events = self.telemetry.clone();
        let observed = InstrumentedStream::new(
            stream,
            move |observation: &mut Observation, item: &Result<norte_core::StreamEvent>| {
                match item {
                    Ok(event) => {
                        observation.event(event);
                        if let Some(gap) = observation.last_gap() {
                            // One provider event can decode into several
                            // neutral events, so this interval is Norte's own
                            // event interval, never the convention's chunk one.
                            events
                                .instruments()
                                .time_per_output_event
                                .record(gap.as_secs_f64(), &event_attributes);
                        }
                    }
                    // Recorded, not finalized: the stream may keep yielding,
                    // and the wrapper stays transparent until it ends.
                    Err(error) => observation.mark_failed(error_type(error)),
                }
            },
            finish,
        )
        .with_observation(observation)
        .with_context(span_context);
        Ok(Box::pin(observed))
    }
}

/// The attributes of a span whose operation ended: the response's own, the
/// error class, and the status the outcome implies.
pub(crate) fn end_span(span_context: &Context, observation: &Observation) {
    let span = span_context.span();
    for attribute in attributes::response_attributes(observation) {
        span.set_attribute(attribute);
    }
    if let Some(kind) = observation.outcome().error_type() {
        span.set_attribute(KeyValue::new(ERROR_TYPE, kind.to_owned()));
    }
    span.set_status(status(observation));
    span.end();
}
