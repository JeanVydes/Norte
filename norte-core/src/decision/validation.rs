//! Provider-neutral validation of decision evidence and question budgets.

use crate::{
    Error, Result,
    decision::{ChoiceValue, DecisionRequest, Evidence, Question, QuestionKind},
};
use serde_json::value::RawValue;

/// Build an invalid-input error for a local assessment check.
#[must_use]
pub fn invalid(reason: &str) -> Error {
    Error::InvalidInput(reason.into())
}

/// Text or a validated, borrowed user-authored JSON object/array. The SDK does not know
/// its schema and preserves the original document, including decimal precision.
pub enum EvidenceRef<'a> {
    /// Plain text, never parsed as JSON.
    Text(&'a str),
    /// Caller-owned structured content validated by the JSON parser.
    Structured(&'a RawValue),
}
/// Validate text or structured evidence under the caller's byte budget.
/// # Errors
/// Rejects oversized input, malformed JSON and scalar values offered as structured evidence.
pub fn evidence(budget: usize, r: &DecisionRequest) -> Result<EvidenceRef<'_>> {
    match r.state() {
        Evidence::Text(text) => {
            bound(text.len(), budget)?;
            Ok(EvidenceRef::Text(text))
        }
        Evidence::Structured(s) => {
            bound(s.len(), budget)?;
            let raw: &RawValue = serde_json::from_str(s)?;
            if !raw.get().starts_with(['{', '[']) {
                return Err(invalid("expected structured object or array"));
            }
            Ok(EvidenceRef::Structured(raw))
        }
    }
}
/// Check the item count and cumulative input budget before encoding questions.
///
/// # Errors
/// Rejects excessive input bytes, empty names, or counts outside one through the supplied maximum.
pub fn check_questions(budget: usize, r: &DecisionRequest, max: usize) -> Result<()> {
    if !(1..=max).contains(&r.questions().len()) {
        return Err(invalid("decision question count outside native limits"));
    }
    let mut total = 0usize;
    for (name, q) in r.questions() {
        if name.is_empty() {
            return Err(invalid("invalid question name"));
        }
        total = total
            .saturating_add(name.len())
            .saturating_add(question_bytes(q));
        bound(total, budget)?;
    }
    Ok(())
}
/// Estimate the source bytes a question contributes to a request.
#[must_use]
pub fn question_bytes(q: &Question) -> usize {
    let initial = q.instructions.len();
    match &q.kind {
        QuestionKind::Predicate { positive, negative } => [positive, negative]
            .into_iter()
            .flatten()
            .fold(initial, |n, s| n.saturating_add(s.len())),
        QuestionKind::Choice(c) => c.iter().fold(initial, |n, (k, v)| {
            n.saturating_add(match k {
                ChoiceValue::Text(s) => s.len(),
                ChoiceValue::Boolean(_) => 1,
            })
            .saturating_add(v.as_ref().map_or(0, String::len))
        }),
        QuestionKind::Score(s) => s.iter().fold(initial, |n, l| {
            n.saturating_add(l.label.len())
                .saturating_add(l.description.as_ref().map_or(0, String::len))
        }),
    }
}

fn bound(n: usize, budget: usize) -> Result<()> {
    if n > budget {
        Err(Error::LimitExceeded {
            what: "decision input bytes".into(),
            limit: budget,
        })
    } else {
        Ok(())
    }
}
