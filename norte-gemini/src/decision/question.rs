//! Typed inbound question criteria; commercial identity never selects a schema.
use norte_core::{
    Result,
    decision::{ChoiceValue, Question, QuestionKind, validation::invalid},
};
use norte_http::ported::binding::JsonBinding;
use serde::Serialize;
use std::collections::BTreeMap;
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub(super) enum NativeQuestion<'a> {
    Noul {
        instructions: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        criteria: Option<Binary<'a>>,
    },
    Choice {
        instructions: &'a str,
        criteria: BTreeMap<&'a str, Option<&'a str>>,
    },
    Score {
        instructions: &'a str,
        criteria: Vec<&'a str>,
    },
}
#[derive(Serialize)]
pub(super) struct Binary<'a> {
    #[serde(rename = "true_description", skip_serializing_if = "Option::is_none")]
    positive: Option<&'a str>,
    #[serde(rename = "false_description", skip_serializing_if = "Option::is_none")]
    negative: Option<&'a str>,
}
pub(super) fn encode<'a>(b: &JsonBinding, q: &'a Question) -> Result<NativeQuestion<'a>> {
    let instructions = &q.instructions;
    Ok(match &q.kind {
        QuestionKind::Predicate { positive, negative } => NativeQuestion::Noul {
            instructions,
            criteria: (positive.is_some() || negative.is_some()).then_some(Binary {
                positive: positive.as_deref(),
                negative: negative.as_deref(),
            }),
        },
        QuestionKind::Choice(choices) => {
            if !(2..=255).contains(&choices.len()) {
                return Err(invalid("choice count outside declared limits"));
            }
            let mut criteria = BTreeMap::new();
            for (key, v) in choices {
                let ChoiceValue::Text(s) = key else {
                    return Err(b.unsupported("boolean named-map choice"));
                };
                if s.is_empty() || s.trim() != s || s.chars().any(char::is_control) {
                    return Err(invalid("invalid decision option name"));
                }
                criteria.insert(s.as_str(), Some(v.as_deref().unwrap_or_default()));
            }
            NativeQuestion::Choice {
                instructions,
                criteria,
            }
        }
        QuestionKind::Score(levels) => {
            if !(2..=255).contains(&levels.len()) || levels.iter().any(|l| l.label.is_empty()) {
                return Err(invalid("invalid score rubric"));
            }
            if levels.iter().any(|l| l.description.is_some()) {
                return Err(b.unsupported("separate score descriptions"));
            }
            NativeQuestion::Score {
                instructions,
                criteria: levels.iter().map(|l| l.label.as_str()).collect(),
            }
        }
    })
}
