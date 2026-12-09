//! The instruments of this crate, created once and shared by every operation.
//!
//! A meter creates an instrument, not a request: creating them per call would
//! make the SDK pay for a lookup on every delta, and duplicate instruments for
//! one metric lower its performance. So they live here, built once from the
//! host's [`opentelemetry::metrics::Meter`], and every span and stream clones the handles.
//!
//! Recording does not depend on sampling: a metric is recorded whether or not
//! its trace span was sampled, because the two pipelines are separate and a
//! sampler must not silently remove usage measurements.

use opentelemetry::KeyValue;
use opentelemetry::metrics::{Counter, Histogram, Meter};

use crate::layer::OperationIdentity;
use crate::semconv::{ERROR_TYPE, gen_ai, http, metrics, norte};
use crate::state::{Observation, Outcome};
use crate::transport::HttpMeasurement;

/// The instruments one host's meter provides.
#[derive(Clone)]
pub struct Instruments {
    /// Inference duration, in seconds.
    pub inference_duration: Histogram<f64>,
    /// Time to the first chunk, in seconds.
    pub time_to_first_chunk: Histogram<f64>,
    /// Time between neutral output events, in seconds.
    pub time_per_output_event: Histogram<f64>,
    /// Input tokens, recorded once per operation.
    pub input_tokens: Counter<u64>,
    /// Output tokens, recorded once per operation.
    pub output_tokens: Counter<u64>,
    /// Input tokens served from a cache.
    pub cache_read_tokens: Counter<u64>,
    /// Input tokens written to a cache.
    pub cache_write_tokens: Counter<u64>,
    /// Output tokens spent reasoning.
    pub reasoning_tokens: Counter<u64>,
    /// Logical capability call duration; distinct from remote job runtime.
    pub operation_duration: Histogram<f64>,
    /// Embeddings duration, in seconds.
    pub embeddings_duration: Histogram<f64>,
    /// Embedding input tokens, per embeddings operation: the convention
    /// defines it as a histogram, not a counter.
    pub embeddings_input_tokens: Histogram<u64>,
    /// One logical HTTP operation's duration, in seconds.
    pub http_duration: Histogram<f64>,
    /// Time from sending to the response headers, in seconds.
    pub http_time_to_headers: Histogram<f64>,
    /// Time from sending to the first non-empty body chunk, in seconds.
    pub http_time_to_first_body_chunk: Histogram<f64>,
    /// Bytes of response body observed.
    pub http_body_bytes: Counter<u64>,
    /// Connection retries the transport performed.
    pub http_transport_retries: Counter<u64>,
    /// The wait a provider asked for before a retry, in seconds.
    pub http_retry_after: Histogram<f64>,
    /// Model streams abandoned before their end.
    pub stream_abandoned: Counter<u64>,
}

impl Instruments {
    /// Builds every instrument once from `meter`.
    #[must_use]
    pub fn new(meter: &Meter) -> Self {
        Self {
            inference_duration: meter
                .f64_histogram(metrics::INFERENCE_DURATION)
                .with_unit("s")
                .with_description("GenAI client inference operation duration")
                .build(),
            time_to_first_chunk: meter
                .f64_histogram(metrics::TIME_TO_FIRST_CHUNK)
                .with_unit("s")
                .with_description("Time to the first chunk of a streaming inference response")
                .build(),
            time_per_output_event: meter
                .f64_histogram(norte::TIME_PER_OUTPUT_EVENT)
                .with_unit("s")
                .with_description(
                    "Time between neutral output events, which are not provider chunks",
                )
                .build(),
            input_tokens: meter
                .u64_counter(metrics::INPUT_TOKENS)
                .with_unit("{token}")
                .with_description("Input tokens reported by the provider")
                .build(),
            output_tokens: meter
                .u64_counter(metrics::OUTPUT_TOKENS)
                .with_unit("{token}")
                .with_description("Output tokens reported by the provider")
                .build(),
            cache_read_tokens: meter
                .u64_counter(metrics::CACHE_READ_TOKENS)
                .with_unit("{token}")
                .with_description("Input tokens served from a provider-managed cache")
                .build(),
            cache_write_tokens: meter
                .u64_counter(metrics::CACHE_WRITE_TOKENS)
                .with_unit("{token}")
                .with_description("Input tokens written to a provider-managed cache")
                .build(),
            reasoning_tokens: meter
                .u64_counter(metrics::REASONING_TOKENS)
                .with_unit("{token}")
                .with_description("Output tokens spent reasoning")
                .build(),
            operation_duration: meter
                .f64_histogram("norte.operation.duration")
                .with_unit("s")
                .with_description("Duration of one logical capability call")
                .build(),
            embeddings_duration: meter
                .f64_histogram(metrics::EMBEDDINGS_DURATION)
                .with_unit("s")
                .with_description("GenAI client embeddings operation duration")
                .build(),
            embeddings_input_tokens: meter
                .u64_histogram(metrics::EMBEDDINGS_INPUT_TOKENS)
                .with_unit("{token}")
                .with_description("Embedding input tokens reported by the provider")
                .build(),
            http_duration: meter
                .f64_histogram(metrics::HTTP_REQUEST_DURATION)
                .with_unit("s")
                .with_description("Duration of one logical HTTP transport operation")
                .build(),
            http_time_to_headers: meter
                .f64_histogram(norte::HTTP_TIME_TO_HEADERS)
                .with_unit("s")
                .with_description("Time from sending a request to its response headers")
                .build(),
            http_time_to_first_body_chunk: meter
                .f64_histogram(norte::HTTP_TIME_TO_FIRST_BODY_CHUNK)
                .with_unit("s")
                .with_description("Time from sending a request to the first non-empty body chunk")
                .build(),
            http_body_bytes: meter
                .u64_counter(norte::HTTP_RECEIVED_BODY_BYTES)
                .with_unit("By")
                .with_description("Response body bytes observed")
                .build(),
            http_transport_retries: meter
                .u64_counter(norte::HTTP_TRANSPORT_RETRIES)
                .with_unit("{retry}")
                .with_description("Connection retries performed by the transport")
                .build(),
            http_retry_after: meter
                .f64_histogram(norte::HTTP_RETRY_AFTER)
                .with_unit("s")
                .with_description("The wait a provider asked for before a retry")
                .build(),
            stream_abandoned: meter
                .u64_counter(norte::STREAM_ABANDONED)
                .with_unit("{stream}")
                .with_description("Model streams dropped before the host read them to the end")
                .build(),
        }
    }

    /// Records one logical HTTP operation, once its body ended or was
    /// abandoned.
    ///
    /// The attributes are the stable HTTP ones and nothing unique to the
    /// request: the method, the scheme, the server, the port, the status code
    /// when a response carried one, and the error class when it failed. A
    /// measurement that never happened (no headers arrived) is not recorded.
    pub fn record_http(&self, measurement: &HttpMeasurement) {
        let mut attributes = vec![
            KeyValue::new(http::REQUEST_METHOD, measurement.method),
            KeyValue::new(http::URL_SCHEME, measurement.scheme),
            KeyValue::new(http::SERVER_ADDRESS, measurement.address.clone()),
            KeyValue::new(http::SERVER_PORT, i64::from(measurement.port)),
        ];
        if let Some(status) = measurement.status {
            attributes.push(KeyValue::new(http::RESPONSE_STATUS_CODE, i64::from(status)));
        }
        if let Some(error) = &measurement.error {
            attributes.push(KeyValue::new(ERROR_TYPE, error.clone()));
        }
        attributes.push(KeyValue::new(norte::OUTCOME, measurement.outcome.as_str()));
        // Every attribute is set before the first measurement: an instrument
        // captures the attribute set it is recorded with.
        self.http_duration
            .record(measurement.duration.as_secs_f64(), &attributes);
        if let Some(headers) = measurement.time_to_headers {
            self.http_time_to_headers
                .record(headers.as_secs_f64(), &attributes);
        }
        if let Some(first) = measurement.time_to_first_body_chunk {
            self.http_time_to_first_body_chunk
                .record(first.as_secs_f64(), &attributes);
        }
        if measurement.body_bytes > 0 {
            self.http_body_bytes
                .add(measurement.body_bytes, &attributes);
        }
        if let Some(retries) = measurement.retries {
            if retries > 0 {
                self.http_transport_retries
                    .add(u64::from(retries), &attributes);
            }
        }
        // The wait is a measurement, not a dimension: as an attribute it would
        // create a new series for every value the provider asks for.
        if let Some(retry_after) = measurement.retry_after {
            self.http_retry_after
                .record(retry_after.as_secs_f64(), &attributes);
        }
    }

    /// Records one finished inference operation: its duration once, the time
    /// to its first chunk when a chunk arrived, and each token counter once,
    /// from the final usage snapshot.
    ///
    /// The attributes are the bounded ones: the operation, the provider (the
    /// standard name when the host gave one, its own id otherwise), the
    /// requested model only when the host allowed it, and the outcome or the
    /// error class. Nothing unique to the request is a dimension, so the series
    /// a metric creates is bounded by what the host configured.
    ///
    /// `norte.stream.abandoned` is incremented here, once, for an observation
    /// finalized as abandoned: it is the only place that sees every final
    /// observation exactly once.
    pub fn record(&self, identity: &OperationIdentity, observation: &Observation) {
        let attributes = identity.attributes(observation);
        self.inference_duration
            .record(observation.elapsed().as_secs_f64(), &attributes);
        if let Some(first) = observation.first_content() {
            self.time_to_first_chunk
                .record(first.as_secs_f64(), &attributes);
        }
        if let Some(usage) = observation.usage() {
            for (name, value) in usage_counters(usage) {
                let value = u64::try_from(value).unwrap_or(0);
                match name {
                    gen_ai::USAGE_INPUT_TOKENS => self.input_tokens.add(value, &attributes),
                    gen_ai::USAGE_OUTPUT_TOKENS => self.output_tokens.add(value, &attributes),
                    gen_ai::USAGE_CACHE_READ => self.cache_read_tokens.add(value, &attributes),
                    gen_ai::USAGE_CACHE_WRITE => self.cache_write_tokens.add(value, &attributes),
                    _ => self.reasoning_tokens.add(value, &attributes),
                }
            }
        }
        if observation.outcome() == Outcome::Abandoned {
            self.stream_abandoned.add(1, &attributes);
        }
    }
}

/// The neutral usage counters as the convention's names, present ones only: a
/// missing counter is unknown, not zero, so it is not recorded.
fn usage_counters(usage: &norte_core::Usage) -> Vec<(&'static str, i64)> {
    let mut counters = Vec::new();
    let fields = [
        (gen_ai::USAGE_INPUT_TOKENS, usage.input_tokens),
        (gen_ai::USAGE_OUTPUT_TOKENS, usage.output_tokens),
        (gen_ai::USAGE_CACHE_READ, usage.cache_read_tokens),
        (gen_ai::USAGE_CACHE_WRITE, usage.cache_write_tokens),
        (gen_ai::USAGE_REASONING, usage.reasoning_tokens),
    ];
    for (name, value) in fields {
        if let Some(value) = value {
            counters.push((name, i64::try_from(value).unwrap_or(i64::MAX)));
        }
    }
    counters
}
