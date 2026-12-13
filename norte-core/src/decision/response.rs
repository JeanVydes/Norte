//! Provider answers to a native decision request.
use std::collections::BTreeMap;

use super::{ChoiceValue, DecisionRequest};
use crate::{ModelRef, Result, Usage};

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
