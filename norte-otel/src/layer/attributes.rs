//! Turning a neutral model and provider into the attributes the `GenAI`
//! conventions define, and into the bounded set of Norte's own.
//!
//! The provider is the one identity this crate refuses to guess: a
//! `ProviderId` is the host's vocabulary, and a vendor that speaks another
//! vendor's wire is not that vendor. When the host says which standard provider
//! it is, the convention's attribute carries that name; otherwise the host's
//! own id is kept under `norte.provider`, which is honest about being custom.

use norte_core::{ModelRef, ModelRequest, ReasoningRequest};
use opentelemetry::KeyValue;

use crate::config::OtelConfig;
use crate::semconv::{gen_ai, http};

/// The provider id as a custom attribute, for a host that did not say which
/// standard provider it is.
pub(crate) const NORTE_PROVIDER: &str = "norte.provider";

/// The attributes a request contributes when its span starts.
///
/// They are the ones a sampler may decide on: the operation, the provider, the
/// model, and the endpoint when it is known.
pub(crate) fn request_attributes(
    request: &ModelRequest,
    config: &OtelConfig,
    server: Option<(&str, u16)>,
) -> Vec<KeyValue> {
    let mut attributes = vec![
        KeyValue::new(gen_ai::OPERATION_NAME, operation_of(request)),
        KeyValue::new(gen_ai::REQUEST_MODEL, request.model.model.to_string()),
        KeyValue::new(gen_ai::REQUEST_STREAM, true),
        KeyValue::new(NORTE_PROVIDER, request.model.provider.to_string()),
    ];
    if let Some(name) = &config.provider_name {
        attributes.push(KeyValue::new(gen_ai::PROVIDER_NAME, name.clone()));
    }
    if let Some((address, port)) = server {
        attributes.push(KeyValue::new(http::SERVER_ADDRESS, address.to_owned()));
        attributes.push(KeyValue::new(http::SERVER_PORT, i64::from(port)));
    }
    let params = &request.params;
    if let Some(max) = params.max_output_tokens {
        attributes.push(KeyValue::new(
            gen_ai::REQUEST_MAX_TOKENS,
            i64::try_from(max).unwrap_or(i64::MAX),
        ));
    }
    if let Some(temperature) = params.temperature {
        attributes.push(KeyValue::new(
            gen_ai::REQUEST_TEMPERATURE,
            f64::from(temperature),
        ));
    }
    if let Some(top_p) = params.top_p {
        attributes.push(KeyValue::new(gen_ai::REQUEST_TOP_P, f64::from(top_p)));
    }
    if let Some(seed) = params.seed {
        attributes.push(KeyValue::new(
            gen_ai::REQUEST_SEED,
            i64::try_from(seed).unwrap_or(i64::MAX),
        ));
    }
    attributes
}

/// The operation name the convention defines for this request.
///
/// It is the wire's operation, not the vendor's: a chat-shaped request is
/// `chat`, whatever adapter answers it. Norte's `Model` port does not say
/// which surface an adapter implements, so the one every adapter answers is
/// `chat`, and a host that knows its adapter is a `generate_content` one can
/// still read the attributes it set.
fn operation_of(_request: &ModelRequest) -> &'static str {
    "chat"
}

/// The reasoning level, when the request named one.
pub(crate) fn reasoning_attributes(request: &ModelRequest) -> Option<KeyValue> {
    match request.reasoning {
        ReasoningRequest::Effort(effort) => Some(KeyValue::new(
            "gen_ai.request.reasoning.level",
            format!("{effort:?}").to_lowercase(),
        )),
        _ => None,
    }
}

/// The attributes that only the end of an operation knows.
pub(crate) fn response_attributes(observation: &crate::state::Observation) -> Vec<KeyValue> {
    let mut attributes = Vec::new();
    if let Some(model) = observation.resolved_model() {
        attributes.push(KeyValue::new(gen_ai::RESPONSE_MODEL, model.to_owned()));
    }
    if let Some(id) = observation.response_id() {
        attributes.push(KeyValue::new(gen_ai::RESPONSE_ID, id.to_owned()));
    }
    let reasons = observation.finish_reasons();
    if !reasons.is_empty() {
        attributes.push(KeyValue::new(
            gen_ai::RESPONSE_FINISH_REASONS,
            reasons.join(","),
        ));
    }
    if let Some(elapsed) = observation.first_content() {
        attributes.push(KeyValue::new(
            gen_ai::RESPONSE_TIME_TO_FIRST_CHUNK,
            elapsed.as_secs_f64(),
        ));
    }
    if let Some(usage) = observation.usage() {
        for (name, value) in usage_attributes(usage) {
            attributes.push(KeyValue::new(name, value));
        }
    }
    attributes
}

/// The neutral usage as the convention's token attributes.
///
/// Every counter is the one the adapter normalized, not one this crate derives:
/// a missing counter is absent, a reported zero is a zero.
pub(crate) fn usage_attributes(usage: &norte_core::Usage) -> Vec<(&'static str, i64)> {
    let mut attributes = Vec::new();
    let counters = [
        (gen_ai::USAGE_INPUT_TOKENS, usage.input_tokens),
        (gen_ai::USAGE_OUTPUT_TOKENS, usage.output_tokens),
        (gen_ai::USAGE_CACHE_READ, usage.cache_read_tokens),
        (gen_ai::USAGE_CACHE_WRITE, usage.cache_write_tokens),
        (gen_ai::USAGE_REASONING, usage.reasoning_tokens),
    ];
    for (name, value) in counters {
        if let Some(value) = value {
            attributes.push((name, i64::try_from(value).unwrap_or(i64::MAX)));
        }
    }
    attributes
}

/// The span name, per the convention: `{operation} {model}`, or the operation
/// alone when the model is unknown.
pub(crate) fn span_name(operation: &str, model: Option<&ModelRef>) -> String {
    match model {
        Some(model) => format!("{operation} {}", model.model),
        None => operation.to_owned(),
    }
}

/// The normalized error classification, a bounded value.
///
/// It is the provider kind's own name, never a message: a provider body may
/// carry anything, and a metric dimension must not.
pub(crate) fn error_type(error: &norte_core::Error) -> String {
    match error.provider_kind() {
        Some(kind) => format!("{kind:?}").to_lowercase(),
        None => "other".to_owned(),
    }
}
