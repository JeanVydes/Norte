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
mod request;
mod response;

pub use request::{ChoiceValue, DecisionRequest, Evidence, Level, Question, QuestionKind};
pub use response::{DecisionAnswer, DecisionModel, DecisionOutcome, DecisionResponse};

/// Exact answer correlation and domain distribution validation.
pub mod correlation;
/// Input and aggregate bounds that wire codecs may share.
pub mod validation;
