//! Correlates every named answer, selected alternative and ordered level before returning it.
use crate::{
    Error, Result,
    decision::{ChoiceValue, DecisionAnswer, Level, Question, QuestionKind},
};

use std::collections::BTreeMap;
/// Build the standard error for uncorrelated answers.
#[must_use]
pub fn bad() -> Error {
    Error::Codec("invalid or uncorrelated native decision result".into())
}
/// Decoded answers indexed by the original question names.
pub type Answers = BTreeMap<String, DecisionAnswer>;
/// Caller-supplied questions indexed by name.
pub type Questions = BTreeMap<String, Question>;
/// Correlate typed native answers with the submitted question names and expected kinds.
/// # Errors
/// Rejects missing, duplicate or unexpected answers and schema mismatches.
pub fn typed<A>(
    rows: impl IntoIterator<Item = (String, A)>,
    expected: &Questions,
    decode: impl Fn(A, &QuestionKind) -> Result<DecisionAnswer>,
) -> Result<Answers> {
    let mut out = Answers::new();
    for (name, row) in rows {
        let q = expected.get(&name).ok_or_else(bad)?;
        if out.insert(name, decode(row, &q.kind)?).is_some() {
            return Err(bad());
        }
    }
    if out.len() != expected.len() {
        return Err(bad());
    }
    Ok(out)
}
/// A finite probability suitable for deriving native response DTOs. Invalid values cannot be deserialized.
#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(try_from = "f64")]
pub struct Probability(f64);
impl TryFrom<f64> for Probability {
    type Error = Error;
    fn try_from(p: f64) -> Result<Self> {
        if (0.0..=1.0).contains(&p) {
            Ok(Self(p))
        } else {
            Err(bad())
        }
    }
}
impl From<Probability> for f64 {
    fn from(p: Probability) -> Self {
        p.0
    }
}
/// Validated probabilities keyed by domain choice values.
pub type Probs = BTreeMap<ChoiceValue, f64>;
/// Validate the selected value and complete choice distribution.
///
/// # Errors
/// Rejects unknown choices, duplicate keys, or an incomplete distribution.
pub fn choice(
    selected: ChoiceValue,
    probabilities: Probs,
    confidence: f64,
    options: &BTreeMap<ChoiceValue, Option<String>>,
) -> Result<DecisionAnswer> {
    if !(0.0..=1.0).contains(&confidence)
        || probabilities.values().any(|p| !(0.0..=1.0).contains(p))
        || !options.contains_key(&selected)
        || !options.keys().eq(probabilities.keys())
    {
        return Err(bad());
    }
    Ok(DecisionAnswer::Choice {
        selected,
        probabilities,
        confidence,
    })
}
/// Correlate predictions from a protocol whose alternative identifiers are text.
/// A label such as `"true"` remains distinct from the boolean alternative `true`.
///
/// # Errors
/// Rejects a selected label or distribution that does not match the submitted alternatives.
pub fn text_choice(
    selected: String,
    probabilities: BTreeMap<String, Probability>,
    confidence: Probability,
    options: &BTreeMap<ChoiceValue, Option<String>>,
) -> Result<DecisionAnswer> {
    choice(
        ChoiceValue::Text(selected),
        probabilities
            .into_iter()
            .map(|(k, p)| (ChoiceValue::Text(k), p.into()))
            .collect(),
        confidence.into(),
        options,
    )
}

/// Rubric labels and probabilities in caller-specified order.
pub type Levels = Vec<(String, f64)>;
/// Join separately indexed labels and probabilities in rubric order. The codec
/// supplies its own index representation; the domain never parses native keys.
///
/// # Errors
/// Rejects missing or additional indices in either map.
pub fn indexed_levels<K: Ord>(
    mut labels: BTreeMap<K, String>,
    mut probabilities: BTreeMap<K, Probability>,
    count: usize,
    key_at: impl Fn(usize) -> K,
) -> Result<Levels> {
    if labels.len() != count || probabilities.len() != count {
        return Err(bad());
    }
    (0..count)
        .map(|index| {
            let key = key_at(index);
            Ok((
                labels.remove(&key).ok_or_else(bad)?,
                probabilities.remove(&key).ok_or_else(bad)?.into(),
            ))
        })
        .collect()
}

/// Validate the numeric position and native distribution against an ordered rubric.
///
/// # Errors
/// Rejects malformed probabilities, rubric labels, or positions outside the supplied rubric.
pub fn score(
    position: f64,
    levels: Levels,
    confidence: f64,
    expected: &[Level],
) -> Result<DecisionAnswer> {
    let max = f64::from(u32::try_from(expected.len().saturating_sub(1)).map_err(|_| bad())?);
    if !(0.0..=1.0).contains(&confidence)
        || levels.iter().any(|(_, p)| !(0.0..=1.0).contains(p))
        || !(0.0..=max).contains(&position)
        || !levels
            .iter()
            .map(|(s, _)| s)
            .eq(expected.iter().map(|l| &l.label))
    {
        return Err(bad());
    }
    Ok(DecisionAnswer::Score {
        position,
        levels,
        confidence,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexed_parts_follow_rubric_order_and_reject_equal_sized_misaligned_maps() -> Result<()> {
        let expected: Vec<_> = (0..12).map(|i| format!("level {i}")).collect();
        let labels: BTreeMap<_, _> = expected
            .iter()
            .enumerate()
            .map(|(i, label)| (i.to_string(), label.clone()))
            .collect();
        let half = Probability::try_from(0.5)?;
        let mut probabilities: BTreeMap<_, _> =
            labels.keys().map(|key| (key.clone(), half)).collect();
        let levels = indexed_levels(labels.clone(), probabilities.clone(), expected.len(), |i| {
            i.to_string()
        })?;
        assert_eq!(
            levels
                .into_iter()
                .map(|(label, _)| label)
                .collect::<Vec<_>>(),
            expected
        );
        let (last, value) = probabilities.remove_entry("11").expect("fixture level");
        probabilities.insert(format!("0{last}"), value);
        assert!(indexed_levels(labels, probabilities, 12, |i| i.to_string()).is_err());
        Ok(())
    }
}
