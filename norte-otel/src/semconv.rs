//! The semantic-convention revision this crate follows, and the names it uses.
//!
//! One revision is pinned, not the latest of each document: the `GenAI`
//! conventions are still in development and renamed their metrics between
//! revisions, so mixing a newer metric name with an older attribute name would
//! describe a convention no document defines.
//!
//! The revision is the `GenAI` conventions at commit
//! `398396e1b3244aeb1792a29eb64fef25b5339acb` of
//! `open-telemetry/semantic-conventions-genai`, whose documents define:
//!
//! - the inference span `gen_ai.client.inference`, and the metrics
//!   `gen_ai.client.inference.duration` and
//!   `gen_ai.client.inference.time_to_first_chunk`;
//! - the token metrics `gen_ai.client.inference.usage.*` and
//!   `gen_ai.client.embeddings.operation.input_tokens`;
//! - the embeddings span `gen_ai.client.embeddings` and the metric
//!   `gen_ai.client.embeddings.duration`.
//!
//! The HTTP names are the stable ones of the general conventions
//! (`http.request.method`, `http.response.status_code`, `server.address`,
//! `server.port`, `url.scheme`), which the `GenAI` ones reuse.
//!
//! What Norte cannot express under a standard name is kept under
//! [`crate::semconv::norte`]: an interval between neutral events is not the convention's chunk
//! interval, and a provider id the host did not map to a standard one is not a
//! standard provider.
//!
//! The revision also defines `gen_ai.client.inference.time_per_output_chunk`,
//! which is not emitted: a chunk is a decoded provider event, and Norte's
//! neutral stream does not say which provider event produced which of its
//! events. The interval between neutral events is recorded as
//! [`crate::semconv::norte::TIME_PER_OUTPUT_EVENT`] instead, never under the standard name.
//!
//! This follows the revision's names, not every requirement of it: the
//! documents ask for attributes Norte's contracts do not expose (service
//! tiers, per-modality token breakdowns, output messages), and this crate
//! records only what it can observe.

/// The scope name every instrument of this crate is created under: the crate
/// itself, so a collector can tell Norte's telemetry from any other's.
pub const SCOPE: &str = "norte-otel";

/// The scope version, which is the crate's own.
pub const SCOPE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The `GenAI` span type of one inference operation, whose span is named
/// `{operation} {model}`.
pub const SPAN_INFERENCE: &str = "gen_ai.client.inference";

/// The `GenAI` span type of one embeddings operation.
pub const SPAN_EMBEDDINGS: &str = "gen_ai.client.embeddings";

/// The attributes of the `GenAI` spans and metrics.
pub mod gen_ai {
    /// The operation: `chat`, `generate_content`, `embeddings`, …
    pub const OPERATION_NAME: &str = "gen_ai.operation.name";
    /// The provider, in the convention's own vocabulary (`openai`,
    /// `anthropic`, `aws.bedrock`, …).
    pub const PROVIDER_NAME: &str = "gen_ai.provider.name";
    /// The model the request names.
    pub const REQUEST_MODEL: &str = "gen_ai.request.model";
    /// The model the response resolved to.
    pub const RESPONSE_MODEL: &str = "gen_ai.response.model";
    /// The output limit the request asked for.
    pub const REQUEST_MAX_TOKENS: &str = "gen_ai.request.max_tokens";
    /// The sampling temperature.
    pub const REQUEST_TEMPERATURE: &str = "gen_ai.request.temperature";
    /// The nucleus-sampling mass.
    pub const REQUEST_TOP_P: &str = "gen_ai.request.top_p";
    /// The seed, when the wire takes one.
    pub const REQUEST_SEED: &str = "gen_ai.request.seed";
    /// Whether the request streams, which Norte's always do.
    pub const REQUEST_STREAM: &str = "gen_ai.request.stream";
    /// Why the model stopped, a string array with one entry per generation.
    pub const RESPONSE_FINISH_REASONS: &str = "gen_ai.response.finish_reasons";
    /// The id of the response the provider produced.
    pub const RESPONSE_ID: &str = "gen_ai.response.id";
    /// The time to the first chunk, in seconds, on the span.
    pub const RESPONSE_TIME_TO_FIRST_CHUNK: &str = "gen_ai.response.time_to_first_chunk";
    /// The input tokens the provider reported.
    pub const USAGE_INPUT_TOKENS: &str = "gen_ai.usage.input_tokens";
    /// The output tokens the provider reported.
    pub const USAGE_OUTPUT_TOKENS: &str = "gen_ai.usage.output_tokens";
    /// The input tokens served from a cache.
    pub const USAGE_CACHE_READ: &str = "gen_ai.usage.cache_read.input_tokens";
    /// The input tokens written to a cache.
    pub const USAGE_CACHE_WRITE: &str = "gen_ai.usage.cache_write.input_tokens";
    /// The output tokens spent reasoning.
    pub const USAGE_REASONING: &str = "gen_ai.usage.reasoning.output_tokens";
    /// The conversation the operation belongs to, opt-in.
    pub const CONVERSATION_ID: &str = "gen_ai.conversation.id";
    /// The width the embeddings request asked for.
    pub const EMBEDDING_DIMENSION_COUNT: &str = "gen_ai.embeddings.dimension.count";
}

/// The attributes the HTTP span carries.
pub mod http {
    /// The method, uppercase.
    pub const REQUEST_METHOD: &str = "http.request.method";
    /// The status code the response carried.
    pub const RESPONSE_STATUS_CODE: &str = "http.response.status_code";
    /// The ordinal of a resend attempt, which the head's retry count is.
    pub const RESEND_COUNT: &str = "http.request.resend_count";
    /// The scheme of the URL.
    pub const URL_SCHEME: &str = "url.scheme";
    /// The host, without a path or query.
    pub const SERVER_ADDRESS: &str = "server.address";
    /// The port, when it is not the scheme's default.
    pub const SERVER_PORT: &str = "server.port";
    /// The provider's id for the request, a high-cardinality span attribute.
    pub const REQUEST_ID: &str = "norte.http.request_id";
    /// The wait the provider asked for, in seconds, when it asked.
    pub const RETRY_AFTER: &str = "norte.http.retry_after";
}

/// The error classification every signal shares.
pub const ERROR_TYPE: &str = "error.type";

/// The names Norte records for what no convention defines, under its own
/// namespace so a standard one is never occupied by an invented meaning.
pub mod norte {
    /// The provider id the host configured, beside the standard name when the
    /// host gave one.
    pub const PROVIDER: &str = "norte.provider";
    /// The bounded outcome class of an operation.
    pub const OUTCOME: &str = "norte.outcome";
    /// The inputs of an embeddings request.
    pub const EMBEDDING_INPUTS: &str = "norte.embeddings.input_count";
    /// The width of the vectors that came back, when they are uniform.
    pub const EMBEDDING_RETURNED_DIMENSIONS: &str = "norte.embeddings.returned_dimensions";
    /// The time between two neutral output events, in seconds, where an output
    /// event is one carrying new, non-empty output. It is not the convention's
    /// chunk interval: one provider event may decode into several neutral
    /// ones, so this is Norte's own measure and never the standard name.
    pub const TIME_PER_OUTPUT_EVENT: &str = "norte.stream.time_per_output_event";
    /// The model streams that ended before the host read them to the end.
    pub const STREAM_ABANDONED: &str = "norte.stream.abandoned";
    /// The time from sending a request to its response headers, in seconds.
    pub const HTTP_TIME_TO_HEADERS: &str = "norte.http.time_to_headers";
    /// The time from sending a request to its first non-empty body chunk, in
    /// seconds.
    pub const HTTP_TIME_TO_FIRST_BODY_CHUNK: &str = "norte.http.time_to_first_body_chunk";
    /// The response body bytes observed.
    pub const HTTP_RECEIVED_BODY_BYTES: &str = "norte.http.received_body_bytes";
    /// The connection retries the transport performed.
    pub const HTTP_TRANSPORT_RETRIES: &str = "norte.http.transport_retries";
    /// The wait a provider asked for before a retry, in seconds: the value of a
    /// histogram, never a metric dimension.
    pub const HTTP_RETRY_AFTER: &str = "norte.http.retry_after";
    /// The embedding input tokens.
    pub const EMBEDDING_INPUT_TOKENS: &str = "norte.embeddings.input_tokens";
}

/// The metrics of the `GenAI` conventions and of this crate.
pub mod metrics {
    /// Inference duration, seconds.
    pub const INFERENCE_DURATION: &str = "gen_ai.client.inference.duration";
    /// Time to the first chunk, seconds.
    pub const TIME_TO_FIRST_CHUNK: &str = "gen_ai.client.inference.time_to_first_chunk";
    /// Input tokens, by operation.
    pub const INPUT_TOKENS: &str = "gen_ai.client.inference.usage.input_tokens";
    /// Output tokens, by operation.
    pub const OUTPUT_TOKENS: &str = "gen_ai.client.inference.usage.output_tokens";
    /// Input tokens served from a cache.
    pub const CACHE_READ_TOKENS: &str = "gen_ai.client.inference.usage.cache_read.input_tokens";
    /// Input tokens written to a cache.
    pub const CACHE_WRITE_TOKENS: &str = "gen_ai.client.inference.usage.cache_write.input_tokens";
    /// Output tokens spent reasoning.
    pub const REASONING_TOKENS: &str = "gen_ai.client.inference.usage.reasoning.output_tokens";
    /// Embeddings duration, seconds.
    pub const EMBEDDINGS_DURATION: &str = "gen_ai.client.embeddings.duration";
    /// Embedding input tokens.
    pub const EMBEDDINGS_INPUT_TOKENS: &str = "gen_ai.client.embeddings.operation.input_tokens";
    /// The duration of one logical HTTP operation, seconds.
    pub const HTTP_REQUEST_DURATION: &str = "http.client.request.duration";
}
