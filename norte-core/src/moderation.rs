//! Standalone safety assessment, not a generation-time filter or a host enforcement policy.
use crate::{MediaPart, Message, ModelRef, Result, Usage};
use std::collections::BTreeMap;

/// A moderation request: independent texts or several parts of one example.
pub enum ModerationInput {
    /// Each text gets its own assessment.
    Texts(Vec<String>),
    /// Independent conversations for native chat moderation.
    Chats(Vec<Vec<Message>>),
    /// Jointly assess the included parts and return one assessment.
    Multimodal(Vec<ModerationPart>),
}

/// Evidence submitted for one joint assessment.
pub enum ModerationPart {
    /// Textual evidence.
    Text(String),
    /// Image evidence; supported sources depend on the wire.
    Image(Box<MediaPart>),
}

/// The provider's native verdict for one example. Category names are not normalized.
pub struct Assessment {
    /// Aggregate verdict, when actually reported.
    pub flagged: Option<bool>,
    /// Individual threshold decisions under native category keys.
    pub categories: BTreeMap<String, bool>,
    /// Original scores, with no inference about calibration.
    pub scores: BTreeMap<String, f64>,
    /// Native input type attribution, distinct from absence of this information.
    pub applied_input_types: Option<BTreeMap<String, Vec<String>>>,
}

/// Correlated safety results in the same order as the submitted examples.
pub struct ModerationResponse {
    /// Native response identifier.
    pub id: String,
    /// Provider-reported model.
    pub model: String,
    /// Safety assessments; the SDK never enforces them.
    pub results: Vec<Assessment>,
    /// Only actual provider usage.
    pub usage: Option<Usage>,
}

/// Standalone native moderation port.
#[async_trait::async_trait]
pub trait Moderator: Send + Sync {
    /// Bound model.
    fn reference(&self) -> &ModelRef;
    /// Assess evidence without making application policy decisions.
    async fn moderate(&self, input: ModerationInput) -> Result<ModerationResponse>;
}
