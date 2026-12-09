//! The semantic-convention revision this crate follows, and the names it uses.
//!
//! One revision is pinned, not the latest of each file: the GenAI conventions
//! are still in development and renamed their metrics between revisions, so
//! mixing a newer metric name with an older attribute name would describe a
//! convention no document defines.
//!
//! The revision is the OpenTelemetry semantic conventions for GenAI at
//! `main` as of December 2025, whose client-inference document defines:
//!
//! - the span `gen_ai.client.inference`;
//! - the metrics `gen_ai.client.inference.duration`,
//!   `gen_ai.client.inference.time_to_first_chunk` and
//!   `gen_ai.client.inference.time_per_output_chunk`;
//! - the token metrics under `gen_ai.client.inference.usage.*`.
//!
//! The HTTP names are the stable ones (`http.request.method`,
//! `server.address`, `server.port`, `url.scheme`, `http.response.status_code`),
//! from the general semantic conventions, which the GenAI ones reuse.

/// The scope name every instrument of this crate is created under: the crate
/// itself, so a collector can tell Norte's telemetry from any other's.
pub const SCOPE: &str = "norte-otel";

/// The scope version, which is the crate's own.
pub const SCOPE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The `GenAI` span name of one inference operation.
pub const SPAN_INFERENCE: &str = "gen_ai.client.inference";

/// The `GenAI` span name of one embeddings operation.
pub const SPAN_EMBEDDINGS: &str = "gen_ai.embeddings";

/// The attributes of the `GenAI` spans.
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
    /// Why the model stopped, one entry per generation.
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
}

/// The attributes the HTTP span carries.
pub mod http {
    /// The method, uppercase.
    pub const REQUEST_METHOD: &str = "http.request.method";
    /// The status code the response carried.
    pub const RESPONSE_STATUS_CODE: &str = "http.response.status_code";
    /// The scheme of the URL.
    pub const URL_SCHEME: &str = "url.scheme";
    /// The host, without a path or query.
    pub const SERVER_ADDRESS: &str = "server.address";
    /// The port, when it is not the scheme's default.
    pub const SERVER_PORT: &str = "server.port";
    /// A retry the transport performed, a Norte-specific count.
    pub const TRANSPORT_RETRIES: &str = "norte.http.transport_retries";
    /// The provider's id for the request, a high-cardinality span attribute.
    pub const REQUEST_ID: &str = "norte.http.request_id";
}

/// The error classification every signal shares.
pub const ERROR_TYPE: &str = "error.type";

/// The metrics of the `GenAI` conventions and of this crate.
pub mod metrics {
    /// Inference duration, seconds.
    pub const INFERENCE_DURATION: &str = "gen_ai.client.inference.duration";
    /// Time to the first chunk, seconds.
    pub const TIME_TO_FIRST_CHUNK: &str = "gen_ai.client.inference.time_to_first_chunk";
    /// Time between output chunks, seconds.
    pub const TIME_PER_OUTPUT_CHUNK: &str = "gen_ai.client.inference.time_per_output_chunk";
    /// The duration of one logical HTTP operation, seconds: the HTTP
    /// convention's own name.
    pub const HTTP_REQUEST_DURATION: &str = "http.client.request.duration";
    /// Time from sending to the response headers, seconds.
    pub const HTTP_TIME_TO_HEADERS: &str = "norte.http.time_to_headers";
    /// Time from sending to the first non-empty body chunk, seconds.
    pub const HTTP_TIME_TO_FIRST_BODY_CHUNK: &str = "norte.http.time_to_first_body_chunk";
    /// Bytes of response body observed.
    pub const HTTP_RECEIVED_BODY_BYTES: &str = "norte.http.received_body_bytes";
    /// Connection retries the transport performed, as the head reported them.
    pub const HTTP_TRANSPORT_RETRIES: &str = "norte.http.transport_retries";
    /// Model streams that ended before the host read them to the end.
    pub const STREAM_ABANDONED: &str = "norte.stream.abandoned";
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
    /// Embeddings duration, seconds, a Norte-specific name because the
    /// convention's embeddings document is not what this crate pins.
    pub const EMBEDDINGS_DURATION: &str = "norte.embeddings.duration";
    /// Embedding input tokens.
    pub const EMBEDDINGS_INPUT_TOKENS: &str = "norte.embeddings.input_tokens";
}
