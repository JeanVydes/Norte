//! Turning a neutral model and provider into the attributes the `GenAI`
//! conventions define, and into the bounded set of Norte's own.
//!
//! The provider is the one identity this crate refuses to guess: a
//! `ProviderId` is the host's vocabulary, and a vendor that speaks another
//! vendor's wire is not that vendor. When the host says which standard provider
//! it is, the convention's attribute carries that name; otherwise the host's
//! own id is kept under `norte.provider`, which is honest about being custom.
//!
//! One identity serves every signal. A span and the metrics of the same
//! operation are labelled from the same [`OperationIdentity`], so a provider
//! can never be `subq` on the span and `norte` on the histogram.

use norte_core::{ModelRef, ModelRequest, ReasoningRequest};
use opentelemetry::KeyValue;
use opentelemetry::trace::Status;

use crate::config::OtelConfig;
use crate::semconv::{gen_ai, http, norte};
use crate::state::Observation;

/// What one operation is, captured from the request before it is consumed.
///
/// It holds the identities a metric may be labelled with, not the request:
/// the provider the host configured, the model it asked for, and the operation.
#[derive(Clone, Debug)]
pub struct OperationIdentity {
    operation: &'static str,
    provider: String,
    model: String,
    standard_provider: Option<String>,
    model_in_metrics: bool,
}

impl OperationIdentity {
    /// The identity of one request, read before the request is passed on.
    #[must_use]
    pub fn of(request: &ModelRequest, config: &OtelConfig, operation: &'static str) -> Self {
        Self {
            operation,
            provider: request.model.provider.to_string(),
            model: request.model.model.to_string(),
            standard_provider: config.provider_name.clone(),
            model_in_metrics: config.model_in_metrics,
        }
    }

    /// The operation, as `gen_ai.operation.name` spells it.
    #[must_use]
    pub fn operation(&self) -> &'static str {
        self.operation
    }

    /// The provider id the host configured.
    #[must_use]
    pub fn provider(&self) -> &str {
        &self.provider
    }

    /// The model the request named.
    #[must_use]
    pub fn model(&self) -> &str {
        &self.model
    }

    /// The attributes known when a span starts, which are the ones a sampler
    /// may decide on: the operation, the provider and the model.
    pub(crate) fn span_attributes(&self) -> Vec<KeyValue> {
        let mut attributes = vec![
            KeyValue::new(gen_ai::OPERATION_NAME, self.operation),
            KeyValue::new(gen_ai::REQUEST_MODEL, self.model.clone()),
            KeyValue::new(gen_ai::REQUEST_STREAM, true),
        ];
        attributes.extend(self.provider_attributes());
        attributes
    }

    /// The provider, under the standard name when the host gave one and always
    /// under Norte's own.
    fn provider_attributes(&self) -> Vec<KeyValue> {
        let mut attributes = vec![KeyValue::new(norte::PROVIDER, self.provider.clone())];
        if let Some(name) = &self.standard_provider {
            attributes.push(KeyValue::new(gen_ai::PROVIDER_NAME, name.clone()));
        }
        attributes
    }

    /// The bounded dimensions of an interval recorded while the operation is
    /// still running: the operation, the provider identity and, when the host
    /// allowed it, the requested model. No outcome: it is not known yet, and
    /// would be a lie in flight. The resolved model is not here either, since
    /// it may not have arrived at the first interval.
    pub(crate) fn event_attributes(&self) -> Vec<KeyValue> {
        let mut attributes = vec![KeyValue::new(gen_ai::OPERATION_NAME, self.operation)];
        match &self.standard_provider {
            Some(name) => attributes.push(KeyValue::new(gen_ai::PROVIDER_NAME, name.clone())),
            None => attributes.push(KeyValue::new(norte::PROVIDER, self.provider.clone())),
        }
        if self.model_in_metrics {
            attributes.push(KeyValue::new(gen_ai::REQUEST_MODEL, self.model.clone()));
        }
        attributes
    }

    /// The bounded dimensions of the metrics of this operation.
    ///
    /// The provider is the standard name when the host gave one, and the host's
    /// own id otherwise: never a vendor this crate invented. Every model
    /// dimension, requested or resolved, is present only when the host turned
    /// them on, because each raises the cardinality of every metric it is on.
    pub(crate) fn attributes(&self, observation: &Observation) -> Vec<KeyValue> {
        let mut attributes = self.event_attributes();
        if self.model_in_metrics {
            if let Some(model) = observation.resolved_model() {
                attributes.push(KeyValue::new(gen_ai::RESPONSE_MODEL, model.to_owned()));
            }
        }
        let outcome = observation.outcome();
        if let Some(kind) = outcome.error_type() {
            attributes.push(KeyValue::new(crate::semconv::ERROR_TYPE, kind.to_owned()));
        }
        attributes.push(KeyValue::new(norte::OUTCOME, outcome.as_str()));
        attributes
    }
}

/// The request parameters that are span attributes when the span starts.
pub(crate) fn parameter_attributes(
    request: &ModelRequest,
    server: Option<(&str, u16)>,
) -> Vec<KeyValue> {
    let mut attributes = Vec::new();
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
pub(crate) fn response_attributes(observation: &Observation) -> Vec<KeyValue> {
    let mut attributes = vec![KeyValue::new(
        norte::OUTCOME,
        observation.outcome().as_str(),
    )];
    if let Some(model) = observation.resolved_model() {
        attributes.push(KeyValue::new(gen_ai::RESPONSE_MODEL, model.to_owned()));
    }
    if let Some(id) = observation.response_id() {
        attributes.push(KeyValue::new(gen_ai::RESPONSE_ID, id.to_owned()));
    }
    let reasons = observation.finish_reasons();
    if !reasons.is_empty() {
        let values: Vec<opentelemetry::StringValue> = reasons
            .iter()
            .map(|reason| opentelemetry::StringValue::from(reason.clone()))
            .collect();
        attributes.push(KeyValue::new(
            gen_ai::RESPONSE_FINISH_REASONS,
            opentelemetry::Value::Array(opentelemetry::Array::String(values)),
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

/// The span status of a recorded outcome: an error for a failure, nothing for a
/// normal end or an abandonment, which is not a provider failure.
pub(crate) fn status(observation: &Observation) -> Status {
    match observation.outcome().error_type() {
        // The convention says not to set a description when the error type
        // already says it, and `error.type` is set beside this.
        Some(_) => Status::Error {
            description: std::borrow::Cow::Borrowed(""),
        },
        None => Status::Unset,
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
