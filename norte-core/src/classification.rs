//! Assigns native classifier labels to examples; targets and scores belong to the provider.
use crate::{Message, ModelRef, Result, Usage};
use std::collections::BTreeMap;

/// One result per submitted text, in input order. A classifier may expose
/// multiple independent targets; its scores are not necessarily probabilities.
pub struct ClassificationResponse {
    /// Native response identifier.
    pub id: String,
    /// Model identity reported by the service, which may resolve an alias.
    pub model: String,
    /// Input, then target name, then label and original score.
    pub results: Vec<BTreeMap<String, BTreeMap<String, f64>>>,
    /// Provider-reported usage only.
    pub usage: Option<Usage>,
}

/// Independent samples in one native classifier request.
pub enum ClassificationInput<'a> {
    /// Plain texts sent to the text classifier endpoint.
    Texts(&'a [String]),
    /// Conversations sent to a distinct native chat classification endpoint.
    Chats(&'a [Vec<Message>]),
}

/// Native classifier bound to a model with its own configured targets.
#[async_trait::async_trait]
pub trait Classifier: Send + Sync {
    /// Bound model.
    fn reference(&self) -> &ModelRef;
    /// Score each text without deriving a winning label or setting a threshold.
    async fn classify(&self, input: ClassificationInput<'_>) -> Result<ClassificationResponse>;
}
