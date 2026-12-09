//! Native bounded decisions: the caller asks named questions and receives typed answers.
//! No answer causes an action or implies a host acceptance threshold.
//!
//! ```
//! use norte_core::decision::{DecisionModel, DecisionOutcome, DecisionRequest, Evidence, Question, QuestionKind};
//! use norte_core::Result;
//! use std::collections::BTreeMap;
//!
//! async fn assess(model: &dyn DecisionModel, text: String) -> Result<DecisionOutcome> {
//!     let response = model.decide(DecisionRequest {
//!         state: Evidence::Text(text),
//!         media: Vec::new(),
//!         questions: BTreeMap::from([("readable".into(), Question {
//!             instructions: "Is the writing legible?".into(),
//!             kind: QuestionKind::Predicate { positive: None, negative: None },
//!         })]),
//!     }).await?;
//!     Ok(response.outcome)
//! }
//! ```
use crate::{MediaPart, ModelRef, Result, Usage};
use std::collections::BTreeMap;

/// Shared evidence; structured JSON is a first-class inference input, not a chat message.
pub enum Evidence {
    /// Original text.
    Text(String),
    /// Serialized JSON object or array, validated before transmission.
    Structured(String),
}

/// Description of an ordered level.
pub struct Level {
    /// Level name, at its position in the ordered scale.
    pub label: String,
    /// Optional descriptive guidance on wires that distinguish it from the name.
    pub description: Option<String>,
}

/// A named alternative; boolean true is distinct from the string "true".
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum ChoiceValue {
    /// Literal string option.
    Text(String),
    /// Native boolean option on wires that accept it.
    Boolean(bool),
}

/// The answer space. A predicate returns a probability, never an invented binary threshold.
pub enum QuestionKind {
    /// Probability of truth, with optional descriptions of the opposing outcomes.
    Predicate {
        /// Definition of a positive outcome.
        positive: Option<String>,
        /// Definition of a negative outcome.
        negative: Option<String>,
    },
    /// One of the explicitly named alternatives, each optionally described.
    Choice(BTreeMap<ChoiceValue, Option<String>>),
    /// A probability-weighted position on an ordered scale.
    Score(Vec<Level>),
}

/// A question with instructions and a bounded answer space.
pub struct Question {
    /// Instructions for evaluating the supplied evidence.
    pub instructions: String,
    /// Form of the answer.
    pub kind: QuestionKind,
}

/// One decision call. Question names correlate answers regardless of wire order.
pub struct DecisionRequest {
    /// Shared evidence.
    pub state: Evidence,
    /// Additional media evidence; each wire must reject unsupported kinds and sources.
    pub media: Vec<MediaPart>,
    /// Named questions.
    pub questions: BTreeMap<String, Question>,
}

/// An observed native answer with its reported probability distribution.
#[derive(Debug)]
pub enum DecisionAnswer {
    /// Explicit refusal returned by a wire. No probability or decision is inferred.
    Refusal,
    /// Native probability that the condition is true.
    Predicate {
        /// Probability that the condition is true.
        probability: f64,
        /// Native confidence in the winning outcome, if separately reported.
        confidence: Option<f64>,
    },
    /// Selected option plus native distribution and confidence.
    Choice {
        /// Selected option.
        selected: ChoiceValue,
        /// Probability by submitted option.
        probabilities: BTreeMap<ChoiceValue, f64>,
        /// Reported confidence in the decision, not derived from the scores.
        confidence: f64,
    },
    /// Fractional position on the original rubric.
    Score {
        /// Provider-reported position; not rounded or recalculated.
        position: f64,
        /// Returned level labels and probabilities in rubric order.
        levels: Vec<(String, f64)>,
        /// Provider-reported confidence.
        confidence: f64,
    },
}

/// Request-level content rejection and individual question refusals are not interchangeable.
pub enum DecisionOutcome {
    /// All named questions received results.
    Answers(BTreeMap<String, DecisionAnswer>),
    /// The provider blocked shared evidence before answering any questions.
    Blocked {
        /// Native reason label.
        reason: String,
        /// Optional provider explanation.
        message: Option<String>,
    },
}

/// Result of the native decision endpoint.
pub struct DecisionResponse {
    /// Service-assigned identifier, where present.
    pub id: Option<String>,
    /// Model identity from the response.
    pub model: Option<String>,
    /// Correlated answers or an explicit request-level block.
    pub outcome: DecisionOutcome,
    /// Actual provider usage, including reported zero.
    pub usage: Option<Usage>,
}

/// Direct native decision port, not a routing or structured-generation fallback.
#[async_trait::async_trait]
pub trait DecisionModel: Send + Sync {
    /// Bound model.
    fn reference(&self) -> &ModelRef;
    /// Obtain native answers to bounded questions.
    async fn decide(&self, request: DecisionRequest) -> Result<DecisionResponse>;
}

/// Exact answer correlation and domain distribution validation.
pub mod correlation;
/// Input and aggregate bounds that wire codecs may share.
pub mod validation;
