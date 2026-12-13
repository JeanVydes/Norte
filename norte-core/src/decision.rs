//! Native bounded decisions: the caller asks named questions and receives typed answers.
//! No answer causes an action or implies a host acceptance threshold.
//!
//! ```
//! use norte_core::decision::{DecisionModel, DecisionOutcome, DecisionRequest, Evidence, Question};
//! use norte_core::Result;
//!
//! async fn assess(model: &dyn DecisionModel, text: String) -> Result<DecisionOutcome> {
//!     let request = DecisionRequest::new(Evidence::text(text))
//!         .with_question("readable", Question::predicate("Is the writing legible?"))?;
//!     let response = model.decide(request).await?;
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

impl Evidence {
    /// Uses unmodified text as shared evidence.
    #[must_use]
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(text.into())
    }

    /// Uses a serialized JSON object or array as shared evidence.
    #[must_use]
    pub fn structured(json: impl Into<String>) -> Self {
        Self::Structured(json.into())
    }
}

/// Description of an ordered level.
pub struct Level {
    /// Level name, at its position in the ordered scale.
    pub label: String,
    /// Optional descriptive guidance on wires that distinguish it from the name.
    pub description: Option<String>,
}

impl Level {
    /// Creates a named level without extra descriptive guidance.
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            description: None,
        }
    }

    /// Adds guidance for wires that distinguish a level from its label.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }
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

impl ChoiceValue {
    /// Names a string alternative.
    #[must_use]
    pub fn text(value: impl Into<String>) -> Self {
        Self::Text(value.into())
    }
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

impl QuestionKind {
    /// Requests a probability of truth without imposing an acceptance threshold.
    #[must_use]
    pub fn predicate() -> Self {
        Self::Predicate {
            positive: None,
            negative: None,
        }
    }

    /// Requests a probability with caller-defined positive and negative outcomes.
    #[must_use]
    pub fn predicate_with_outcomes(
        positive: impl Into<String>,
        negative: impl Into<String>,
    ) -> Self {
        Self::Predicate {
            positive: Some(positive.into()),
            negative: Some(negative.into()),
        }
    }

    /// Requests one of the supplied alternatives without descriptions.
    #[must_use]
    pub fn choice(values: impl IntoIterator<Item = ChoiceValue>) -> Self {
        Self::Choice(values.into_iter().map(|value| (value, None)).collect())
    }

    /// Requests a weighted position on the supplied ordered levels.
    #[must_use]
    pub fn score(levels: impl IntoIterator<Item = Level>) -> Self {
        Self::Score(levels.into_iter().collect())
    }
}

/// A question with instructions and a bounded answer space.
pub struct Question {
    /// Instructions for evaluating the supplied evidence.
    pub instructions: String,
    /// Form of the answer.
    pub kind: QuestionKind,
}

impl Question {
    /// Creates a question with an explicit answer space.
    #[must_use]
    pub fn new(instructions: impl Into<String>, kind: QuestionKind) -> Self {
        Self {
            instructions: instructions.into(),
            kind,
        }
    }

    /// Requests a predicate probability for the supplied instructions.
    #[must_use]
    pub fn predicate(instructions: impl Into<String>) -> Self {
        Self::new(instructions, QuestionKind::predicate())
    }

    /// Requests a selection among explicit alternatives.
    #[must_use]
    pub fn choice(
        instructions: impl Into<String>,
        values: impl IntoIterator<Item = ChoiceValue>,
    ) -> Self {
        Self::new(instructions, QuestionKind::choice(values))
    }

    /// Requests a weighted position on an ordered rubric.
    #[must_use]
    pub fn score(instructions: impl Into<String>, levels: impl IntoIterator<Item = Level>) -> Self {
        Self::new(instructions, QuestionKind::score(levels))
    }
}

/// One decision call. Question names correlate answers regardless of wire order.
pub struct DecisionRequest {
    /// Shared evidence.
    state: Evidence,
    /// Additional media evidence; each wire must reject unsupported kinds and sources.
    media: Vec<MediaPart>,
    /// Named questions.
    questions: BTreeMap<String, Question>,
}

impl DecisionRequest {
    /// Starts a decision request with shared evidence and no questions or media.
    #[must_use]
    pub fn new(state: Evidence) -> Self {
        Self {
            state,
            media: Vec::new(),
            questions: BTreeMap::new(),
        }
    }

    /// Adds shared media evidence in caller-specified order.
    #[must_use]
    pub fn with_media(mut self, media: impl IntoIterator<Item = MediaPart>) -> Self {
        self.media.extend(media);
        self
    }

    /// Replaces the shared evidence while preserving questions and media.
    #[must_use]
    pub fn with_state(mut self, state: Evidence) -> Self {
        self.state = state;
        self
    }

    /// Adds a named question, rejecting empty or duplicate names.
    ///
    /// # Errors
    ///
    /// Returns an error if `name` is empty or already present in this request.
    pub fn with_question(mut self, name: impl Into<String>, question: Question) -> Result<Self> {
        let name = name.into();
        if name.is_empty() || self.questions.contains_key(&name) {
            return Err(crate::Error::InvalidInput(
                "decision question name is empty or duplicated".into(),
            ));
        }
        self.questions.insert(name, question);
        Ok(self)
    }

    /// Shared textual or structured evidence.
    #[must_use]
    pub fn state(&self) -> &Evidence {
        &self.state
    }

    /// Additional media evidence.
    #[must_use]
    pub fn media(&self) -> &[MediaPart] {
        &self.media
    }

    /// Named questions in deterministic name order.
    #[must_use]
    pub fn questions(&self) -> &BTreeMap<String, Question> {
        &self.questions
    }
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
