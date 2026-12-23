//! One generation request: the model, the conversation, and what it may use.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::capability::ReasoningRequest;
use crate::domain::message::Message;
use crate::id::{CacheKey, ModelRef, VendorExtensionKey};
use crate::model::{GenerationParams, StreamLimits};
use crate::tool::ToolSpec;
use std::collections::BTreeMap;

/// Everything an adapter needs to produce one generation. Messages are the
/// whole conversation, in order; the last one is what must be answered.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelRequest {
    /// The exact model that must answer.
    pub model: ModelRef,
    /// The whole conversation, in order; the last message is what must be
    /// answered.
    pub messages: Vec<Message>,
    /// The tools the model may call, already resolved from the turn's subset.
    pub tools: Vec<ToolSpec>,
    /// The reasoning ask for this request.
    pub reasoning: ReasoningRequest,
    /// The effective generation parameters (FR-ENG-9).
    pub params: GenerationParams,
    /// Limits applied by Norte's stream accumulator. These do not configure
    /// transport frame sizes or host event-channel capacity.
    pub limits: StreamLimits,
    /// Positions (exclusive end indices into `messages`) at which the provider
    /// may place a prompt-cache breakpoint. Deterministic: computed by
    /// reconstruction and unchanged when a new turn is appended.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cache_boundaries: Vec<u32>,
    /// Optional provider-neutral stable key for prompt-cache routing (for
    /// example `OpenAI`'s `prompt_cache_key`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_key: Option<CacheKey>,
    /// Vendor request extras, keyed `<wire-family>:<field>`; the adapter whose
    /// family matches splices them into its body (Section 12).
    pub extensions: BTreeMap<VendorExtensionKey, Value>,
}

impl ModelRequest {
    /// A request for `model` carrying `messages`, everything else at its
    /// default.
    #[must_use]
    pub fn new(model: ModelRef, messages: Vec<Message>) -> Self {
        Self {
            model,
            messages,
            tools: Vec::new(),
            reasoning: ReasoningRequest::default(),
            params: GenerationParams::default(),
            limits: StreamLimits::default(),
            cache_boundaries: Vec::new(),
            cache_key: None,
            extensions: BTreeMap::new(),
        }
    }

    /// Sets the stable prompt-cache routing key on this request.
    #[must_use]
    pub fn with_cache_key(mut self, key: CacheKey) -> Self {
        self.cache_key = Some(key);
        self
    }
}
