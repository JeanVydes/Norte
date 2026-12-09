//! The embedding decorator: one `EmbeddingModel`, observed.
//!
//! It delegates every method of the port and adds a span around the call: the
//! model, the provider, how many inputs were asked for and how many vectors came
//! back. It never reads an input's content or a vector's, and it changes
//! nothing: the response is the inner model's, field for field.

use std::sync::Arc;

use norte_core::{
    EmbeddingCapabilities, EmbeddingModel, EmbeddingRequest, EmbeddingResponse, ModelRef, Result,
};
use opentelemetry::trace::{SpanKind, Status, TraceContextExt, Tracer};
use opentelemetry::{Context, KeyValue};
use web_time::Instant;

use crate::instruments::Instruments;
use crate::semconv::{ERROR_TYPE, SPAN_EMBEDDINGS, gen_ai};
use crate::telemetry::Telemetry;

/// What an embedding operation records beyond the span.
pub const EMBEDDING_INPUTS: &str = "gen_ai.embeddings.input_count";
/// The dimensions the request asked to truncate to.
pub const EMBEDDING_REQUESTED_DIMENSIONS: &str = "gen_ai.embeddings.requested_dimensions";
/// The width of the vectors that came back.
pub const EMBEDDING_RETURNED_DIMENSIONS: &str = "gen_ai.embeddings.returned_dimensions";

/// An embedding model that records one span and its metrics per call.
pub struct OtelEmbeddingModel {
    inner: Arc<dyn EmbeddingModel>,
    telemetry: Telemetry,
}

impl std::fmt::Debug for OtelEmbeddingModel {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OtelEmbeddingModel")
            .field("telemetry", &self.telemetry)
            .finish_non_exhaustive()
    }
}

impl OtelEmbeddingModel {
    /// A decorator over `inner`, recording under `telemetry`.
    pub fn new(inner: Arc<dyn EmbeddingModel>, telemetry: Telemetry) -> Self {
        Self { inner, telemetry }
    }

    /// The model the decorator wraps.
    #[must_use]
    pub fn inner(&self) -> &Arc<dyn EmbeddingModel> {
        &self.inner
    }
}

#[async_trait::async_trait]
impl EmbeddingModel for OtelEmbeddingModel {
    fn reference(&self) -> &ModelRef {
        self.inner.reference()
    }

    fn capabilities(&self) -> &EmbeddingCapabilities {
        self.inner.capabilities()
    }

    async fn embed(&self, request: EmbeddingRequest) -> Result<EmbeddingResponse> {
        let started = Instant::now();
        let reference = request.model.clone();
        let inputs = request.inputs.len();
        let dimensions = request.dimensions;
        let tracer = self.telemetry.tracer();
        let parent = Context::current();
        let attributes = vec![
            KeyValue::new(gen_ai::OPERATION_NAME, "embeddings"),
            KeyValue::new(gen_ai::REQUEST_MODEL, reference.model.to_string()),
            KeyValue::new(crate::layer::NORTE_PROVIDER, reference.provider.to_string()),
            KeyValue::new(EMBEDDING_INPUTS, i64::try_from(inputs).unwrap_or(i64::MAX)),
        ];
        let span = tracer
            .span_builder(SPAN_EMBEDDINGS)
            .with_kind(SpanKind::Client)
            .with_attributes(attributes)
            .start_with_context(tracer, &parent);
        let span_context = parent.with_span(span);
        let answer = {
            use opentelemetry::context::FutureExt as _;
            self.inner
                .embed(request)
                .with_context(span_context.clone())
                .await
        };
        let elapsed = started.elapsed();
        let span = span_context.span();
        match &answer {
            Ok(response) => {
                let width = response
                    .embeddings
                    .first()
                    .map_or(0, |embedding| embedding.vector.len());
                span.set_attribute(KeyValue::new(
                    EMBEDDING_RETURNED_DIMENSIONS,
                    i64::try_from(width).unwrap_or(i64::MAX),
                ));
                if let Some(requested) = dimensions {
                    span.set_attribute(KeyValue::new(
                        EMBEDDING_REQUESTED_DIMENSIONS,
                        i64::from(requested),
                    ));
                }
                if let Some(tokens) = response.usage.input_tokens {
                    span.set_attribute(KeyValue::new(
                        gen_ai::USAGE_INPUT_TOKENS,
                        i64::try_from(tokens).unwrap_or(i64::MAX),
                    ));
                }
            }
            Err(error) => {
                let kind = crate::transport::error_kind(error);
                span.set_status(Status::error(kind.clone()));
                span.set_attribute(KeyValue::new(ERROR_TYPE, kind));
            }
        }
        span.end();
        self.record(&reference, &answer, elapsed, inputs);
        answer
    }
}

impl OtelEmbeddingModel {
    /// Records the duration and tokens of one embedding call.
    fn record(
        &self,
        reference: &ModelRef,
        answer: &Result<EmbeddingResponse>,
        elapsed: std::time::Duration,
        inputs: usize,
    ) {
        let instruments: &Instruments = self.telemetry.instruments();
        let mut attributes = vec![
            KeyValue::new(gen_ai::OPERATION_NAME, "embeddings"),
            KeyValue::new(gen_ai::PROVIDER_NAME, reference.provider.to_string()),
        ];
        if let Err(error) = answer {
            attributes.push(KeyValue::new(
                ERROR_TYPE,
                crate::transport::error_kind(error),
            ));
        }
        instruments
            .embeddings_duration
            .record(elapsed.as_secs_f64(), &attributes);
        if let Ok(response) = answer {
            if let Some(tokens) = response.usage.input_tokens {
                instruments.embeddings_input_tokens.add(tokens, &attributes);
            }
        }
        let _ = inputs;
    }
}
