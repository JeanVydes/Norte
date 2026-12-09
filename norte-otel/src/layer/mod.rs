//! The `Layer` implementation: one inference operation, its span and its
//! metrics.
//!
//! It wraps the continuation and returns its stream with the same contents,
//! observed. The span stays open until the stream ends because `Norte` reports
//! usage and metadata *after* `Finish`: ending at the finish event would lose
//! the counters that arrive after it. What ends it is the end of the stream, its
//! error, or its abandonment, exactly once.
//!
//! Telemetry never becomes a failure of inference: an exporter's error is not
//! turned into a model error, and nothing here waits on one.

use norte_core::{Continuation, Layer, LayerContext, ModelRequest, ModelStream, Result};
use opentelemetry::trace::{SpanKind, Status, TraceContextExt, Tracer};
use opentelemetry::{Context, KeyValue};

use crate::semconv::{ERROR_TYPE, gen_ai};
use crate::state::{Observation, Outcome};
use crate::stream::InstrumentedStream;
use crate::telemetry::Telemetry;
use attributes::{
    error_type, reasoning_attributes, request_attributes, response_attributes, span_name,
};

mod attributes;

pub(crate) use attributes::NORTE_PROVIDER;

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
        let mut attributes = request_attributes(&request, self.telemetry.config(), None);
        attributes.push(KeyValue::new(gen_ai::OPERATION_NAME, self.operation));
        if self.telemetry.config().session_id {
            attributes.push(KeyValue::new(
                gen_ai::CONVERSATION_ID,
                context.session.to_string(),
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
                let kind = error_type(&error);
                let span = span_context.span();
                span.set_status(Status::error(kind.clone()));
                span.set_attribute(KeyValue::new(ERROR_TYPE, kind.clone()));
                span.end();
                self.record_metrics(&Observation::start(), &kind);
                return Err(error);
            }
        };
        let telemetry = self.telemetry.clone();
        let operation = self.operation;
        // The chunk metric's dimensions are the operation's, not the
        // request's: they are built once here and borrowed for every chunk,
        // instead of a vector per delta.
        let chunk_attributes = chunk_attributes(&telemetry, operation);
        let chunk_telemetry = telemetry.clone();
        let observed = InstrumentedStream::new(
            stream,
            move |observation: &mut Observation, item: &Result<norte_core::StreamEvent>| match item
            {
                Ok(event) => {
                    observation.event(event);
                    if let Some(gap) = observation.last_gap() {
                        chunk_telemetry
                            .instruments()
                            .time_per_output_chunk
                            .record(gap.as_secs_f64(), &chunk_attributes);
                    }
                }
                Err(error) => {
                    observation.finish(Outcome::Failed(error_type(error)));
                }
            },
            move |observation: &Observation| {
                let span = span_context.span();
                for attribute in response_attributes(observation) {
                    span.set_attribute(attribute);
                }
                let outcome = observation.outcome();
                if let Some(kind) = outcome.error_type() {
                    span.set_status(Status::error(kind.to_owned()));
                    span.set_attribute(KeyValue::new(ERROR_TYPE, kind.to_owned()));
                }
                span.end();
                telemetry
                    .instruments()
                    .record(&telemetry, observation, operation);
            },
        );
        Ok(Box::pin(observed))
    }
}

/// The bounded dimensions of the per-chunk metric: the operation and the
/// provider, which do not change during one stream.
fn chunk_attributes(telemetry: &Telemetry, operation: &'static str) -> Vec<KeyValue> {
    let provider = telemetry
        .config()
        .provider_name
        .clone()
        .unwrap_or_else(|| "norte".to_owned());
    vec![
        KeyValue::new(gen_ai::OPERATION_NAME, operation),
        KeyValue::new(gen_ai::PROVIDER_NAME, provider),
    ]
}

impl OtelLayer {
    /// Records the duration of an operation that produced no stream.
    fn record_metrics(&self, observation: &Observation, _error: &str) {
        self.telemetry
            .instruments()
            .record(&self.telemetry, observation, self.operation);
    }
}
