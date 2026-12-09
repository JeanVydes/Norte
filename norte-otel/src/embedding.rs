//! The embedding decorator: one `EmbeddingModel`, observed.
//!
//! It delegates every method of the port and adds a span around the call: the
//! model, the provider, how many inputs were asked for and, when the vectors
//! are uniform, how wide they are. It never reads an input's content or a
//! vector's, and it changes nothing: the response is the inner model's, field
//! for field.
//!
//! The same identity policy as inference applies: the standard provider name
//! when the host configured one and the host's own id under `norte.provider`
//! on the span, the standard name alone as the metric dimension when there is
//! one (so profiles of the same commercial provider aggregate together), and
//! the model dimensions only when the host asked for them. What the convention
//! does not define is named under `norte.`, never under `gen_ai.`.
//!
//! A call that is dropped while it waits is still accounted for: it started,
//! it took time, so its duration is recorded once, as a cancelled operation,
//! without usage, dimensions or a provider failure it did not have.

use std::sync::Arc;

use norte_core::{
    EmbeddingCapabilities, EmbeddingModel, EmbeddingRequest, EmbeddingResponse, ModelRef, Result,
};
use opentelemetry::trace::{SpanKind, Status, TraceContextExt, Tracer};
use opentelemetry::{Context, KeyValue};
use web_time::Instant;

use crate::config::OtelConfig;
use crate::instruments::Instruments;
use crate::semconv::{ERROR_TYPE, SPAN_EMBEDDINGS, gen_ai, norte};
use crate::state::Outcome;
use crate::telemetry::Telemetry;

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

/// What one embedding call asked for, read before the request is consumed.
struct Asked {
    reference: ModelRef,
    inputs: usize,
    dimensions: Option<u32>,
}

impl Asked {
    fn of(request: &EmbeddingRequest) -> Self {
        Self {
            reference: request.model.clone(),
            inputs: request.inputs.len(),
            dimensions: request.dimensions,
        }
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
        let asked = Asked::of(&request);
        let mut call = Call::new(&asked, &self.telemetry);
        let answer = {
            use opentelemetry::context::FutureExt as _;
            self.inner
                .embed(request)
                .with_context(call.span_context.clone())
                .await
        };
        call.finished(&answer);
        answer
    }
}

/// One embedding call in flight: its span, its clock, and the identity its
/// metric is labelled with.
///
/// Dropping it before [`Self::finished`] (a cancelled call) records the
/// duration and the cancelled outcome once, so a dropped future is accounted
/// for like a completed one.
struct Call {
    asked: Asked,
    started: Instant,
    span_context: Context,
    telemetry: Telemetry,
    done: bool,
}

impl Call {
    fn new(asked: &Asked, telemetry: &Telemetry) -> Self {
        let tracer = telemetry.tracer();
        let parent = Context::current();
        let mut attributes = vec![
            KeyValue::new(gen_ai::OPERATION_NAME, "embeddings"),
            KeyValue::new(gen_ai::REQUEST_MODEL, asked.reference.model.to_string()),
            KeyValue::new(norte::PROVIDER, asked.reference.provider.to_string()),
            KeyValue::new(
                norte::EMBEDDING_INPUTS,
                i64::try_from(asked.inputs).unwrap_or(i64::MAX),
            ),
        ];
        // What the request asked for is known before it runs, so it is on the
        // span even when the call fails because of it.
        if let Some(dimensions) = asked.dimensions {
            attributes.push(KeyValue::new(
                gen_ai::EMBEDDING_DIMENSION_COUNT,
                i64::from(dimensions),
            ));
        }
        if let Some(name) = &telemetry.config().provider_name {
            attributes.push(KeyValue::new(gen_ai::PROVIDER_NAME, name.clone()));
        }
        let span = tracer
            .span_builder(SPAN_EMBEDDINGS)
            .with_kind(SpanKind::Client)
            .with_attributes(attributes)
            .start_with_context(tracer, &parent);
        Self {
            asked: Asked {
                reference: asked.reference.clone(),
                inputs: asked.inputs,
                dimensions: asked.dimensions,
            },
            started: Instant::now(),
            span_context: parent.with_span(span),
            telemetry: telemetry.clone(),
            done: false,
        }
    }

    /// Ends the call with the answer it got, exactly once.
    fn finished(&mut self, answer: &Result<EmbeddingResponse>) {
        if self.done {
            return;
        }
        self.done = true;
        let elapsed = self.started.elapsed();
        let span = self.span_context.span();
        let outcome = match answer {
            Ok(response) => {
                if let Some(width) = uniform_width(response) {
                    span.set_attribute(KeyValue::new(
                        norte::EMBEDDING_RETURNED_DIMENSIONS,
                        i64::try_from(width).unwrap_or(i64::MAX),
                    ));
                }
                if let Some(tokens) = response.usage.input_tokens {
                    span.set_attribute(KeyValue::new(
                        gen_ai::USAGE_INPUT_TOKENS,
                        i64::try_from(tokens).unwrap_or(i64::MAX),
                    ));
                }
                Outcome::Completed
            }
            Err(error) => {
                let kind = crate::transport::error_kind(error);
                span.set_attribute(KeyValue::new(ERROR_TYPE, kind.clone()));
                span.set_status(Status::error(String::new()));
                Outcome::Failed(kind)
            }
        };
        span.set_attribute(KeyValue::new(norte::OUTCOME, outcome.as_str()));
        span.end();
        self.record(&outcome, answer, elapsed);
    }

    /// Records the duration, and the tokens only when the call answered.
    fn record(
        &self,
        outcome: &Outcome,
        answer: &Result<EmbeddingResponse>,
        elapsed: std::time::Duration,
    ) {
        let instruments: &Instruments = self.telemetry.instruments();
        let config: &OtelConfig = self.telemetry.config();
        let mut attributes = vec![KeyValue::new(gen_ai::OPERATION_NAME, "embeddings")];
        push_provider(&mut attributes, config, &self.asked.reference);
        if config.model_in_metrics {
            attributes.push(KeyValue::new(
                gen_ai::REQUEST_MODEL,
                self.asked.reference.model.to_string(),
            ));
        }
        if let Ok(response) = answer {
            if config.model_in_metrics {
                attributes.push(KeyValue::new(
                    gen_ai::RESPONSE_MODEL,
                    response.model.model.to_string(),
                ));
            }
        }
        if let Some(kind) = outcome.error_type() {
            attributes.push(KeyValue::new(ERROR_TYPE, kind.to_owned()));
        }
        attributes.push(KeyValue::new(norte::OUTCOME, outcome.as_str()));
        instruments
            .embeddings_duration
            .record(elapsed.as_secs_f64(), &attributes);
        if let Ok(response) = answer {
            if let Some(tokens) = response.usage.input_tokens {
                instruments
                    .embeddings_input_tokens
                    .record(tokens, &attributes);
            }
        }
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        // The future was dropped while it waited: the call happened and took
        // time, so it is measured once, as cancelled. No usage, no dimensions
        // and no provider failure are invented.
        self.done = true;
        let elapsed = self.started.elapsed();
        let outcome = Outcome::OpenCancelled;
        let span = self.span_context.span();
        span.set_attribute(KeyValue::new(norte::OUTCOME, outcome.as_str()));
        span.end();
        self.record(&outcome, &Err(norte_core::Error::Cancelled), elapsed);
    }
}

/// The width of the vectors, when every one of them has the same.
///
/// The port does not promise uniform vectors, so a mixed response reports no
/// width instead of the first one's, which would describe only one input.
fn uniform_width(response: &EmbeddingResponse) -> Option<usize> {
    let mut widths = response
        .embeddings
        .iter()
        .map(|embedding| embedding.vector.len());
    let first = widths.next()?;
    widths.all(|width| width == first).then_some(first)
}

/// The provider dimension: the standard name when the host gave one, the
/// host's own id otherwise, never a vendor this crate invented.
fn push_provider(attributes: &mut Vec<KeyValue>, config: &OtelConfig, reference: &ModelRef) {
    match &config.provider_name {
        Some(name) => attributes.push(KeyValue::new(gen_ai::PROVIDER_NAME, name.clone())),
        None => attributes.push(KeyValue::new(
            norte::PROVIDER,
            reference.provider.to_string(),
        )),
    }
}
