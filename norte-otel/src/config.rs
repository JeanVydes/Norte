//! What the instrumentation is allowed to record, and what it must never.
//!
//! The defaults are the conservative ones: durations, usage, the model and the
//! provider are recorded; prompts, answers, reasoning, continuity payloads,
//! tool arguments and results, embedding inputs and vectors are not. There is
//! no content capture in this version, and no switch that would turn it on by
//! accident: what a host may add is correlation identifiers, which are opt-in
//! because they are the high-cardinality ones.

/// The configuration of one instrumented component.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OtelConfig {
    /// The provider name written as `gen_ai.provider.name`, when the host
    /// knows it.
    ///
    /// It is never inferred from the model name, the wire or a URL: a
    /// `ProviderId` is the host's own vocabulary, and a wire-compatible vendor
    /// is not the vendor that defined the wire. Unset, the span carries the
    /// host's provider id under `norte.provider` instead of claiming a
    /// standard identity it does not have.
    pub provider_name: Option<String>,
    /// Whether the session id is a span attribute.
    pub session_id: bool,
    /// Whether the model name is a metric dimension, which raises the
    /// cardinality of every metric it is on.
    pub model_in_metrics: bool,
}

impl OtelConfig {
    /// A configuration with the safe defaults: no session id, no model in
    /// metric dimensions, no provider override.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the provider name, which the host must know to be true.
    #[must_use]
    pub fn with_provider_name(mut self, name: impl Into<String>) -> Self {
        self.provider_name = Some(name.into());
        self
    }

    /// Turns the session id on as a span attribute.
    #[must_use]
    pub fn with_session_id(mut self, enabled: bool) -> Self {
        self.session_id = enabled;
        self
    }

    /// Turns the model on as a metric dimension.
    #[must_use]
    pub fn with_model_in_metrics(mut self, enabled: bool) -> Self {
        self.model_in_metrics = enabled;
        self
    }
}
