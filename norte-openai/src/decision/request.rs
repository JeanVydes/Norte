//! Native ordered decisions request. Only user-authored arbitrary structured evidence uses a JSON tree.
use norte_core::domain::media::UrlSource;
use norte_core::{
    Result,
    decision::{
        ChoiceValue, DecisionRequest, Question, QuestionKind,
        validation::{self, invalid},
    },
};
use norte_http::ported::binding::{JsonBinding, bound};
use serde::Serialize;
use serde_json::{Value, value::RawValue};
use validation::EvidenceRef;
#[derive(Serialize)]
pub(super) struct Request<'a> {
    model: &'a str,
    input: Input<'a>,
    questions: Vec<Named<'a>>,
}
#[derive(Serialize)]
#[serde(untagged)]
enum Input<'a> {
    Text(&'a str),
    Messages(Vec<Message<'a>>),
}
#[derive(Serialize)]
struct Message<'a> {
    role: Role,
    content: Vec<Block<'a>>,
}
#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum Role {
    User,
}
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Block<'a> {
    #[serde(rename = "input_text")]
    Text { text: &'a str },
    #[serde(rename = "input_json")]
    Json { data: &'a RawValue },
    #[serde(rename = "input_image")]
    Image { image_url: String },
}
#[derive(Serialize)]
struct Named<'a> {
    name: &'a str,
    instructions: &'a str,
    #[serde(flatten)]
    kind: Kind<'a>,
}
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Kind<'a> {
    Predicate,
    Choice { choices: Vec<Alternative<'a>> },
    Score { levels: Vec<Band<'a>> },
}
#[derive(Serialize)]
struct Alternative<'a> {
    value: &'a ChoiceValue,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<&'a str>,
}
#[derive(Serialize)]
struct Band<'a> {
    label: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<&'a str>,
}
pub(super) fn encode_request<'a>(
    b: &'a JsonBinding,
    r: &'a DecisionRequest,
) -> Result<Request<'a>> {
    validation::check_questions(b.byte_limit(), r, 400)?;
    let state = validation::evidence(b.byte_limit(), r)?;
    if let EvidenceRef::Structured(raw) = &state {
        bound(raw.get().len(), 256 * 1024)?;
        openai_json(&serde_json::from_str(raw.get())?)?;
    }
    let questions = r
        .questions()
        .iter()
        .map(|(n, q)| question(b, n, q))
        .collect::<Result<_>>()?;
    let input = match state {
        EvidenceRef::Text(text) if r.media().is_empty() => Input::Text(text),
        state => {
            let mut content = vec![match state {
                EvidenceRef::Text(text) => Block::Text { text },
                EvidenceRef::Structured(data) => Block::Json { data },
            }];
            let mut bytes = 0usize;
            for m in r.media() {
                let image_url =
                    b.reference_url(UrlSource::image(m, &b.reference().provider)?, bytes)?;
                bytes = bytes.saturating_add(image_url.len());
                content.push(Block::Image { image_url });
            }
            Input::Messages(vec![Message {
                role: Role::User,
                content,
            }])
        }
    };
    Ok(Request {
        model: b.reference().model.as_str(),
        input,
        questions,
    })
}
fn question<'a>(b: &JsonBinding, name: &'a str, q: &'a Question) -> Result<Named<'a>> {
    let kind = match &q.kind {
        QuestionKind::Predicate {
            positive: None,
            negative: None,
        } => Kind::Predicate,
        QuestionKind::Predicate { .. } => return Err(b.unsupported("separate predicate criteria")),
        QuestionKind::Choice(c) => {
            if !(2..=255).contains(&c.len()) {
                return Err(invalid("invalid choice count"));
            }
            Kind::Choice {
                choices: c
                    .iter()
                    .map(|(value, d)| Alternative {
                        value,
                        description: d.as_deref(),
                    })
                    .collect(),
            }
        }
        QuestionKind::Score(s) => {
            if !(2..=10).contains(&s.len()) {
                return Err(invalid("invalid score levels"));
            }
            Kind::Score {
                levels: s
                    .iter()
                    .map(|l| Band {
                        label: &l.label,
                        description: l.description.as_deref(),
                    })
                    .collect(),
            }
        }
    };
    Ok(Named {
        name,
        instructions: &q.instructions,
        kind,
    })
}
fn openai_json(v: &Value) -> Result<()> {
    if v.as_array()
        .is_some_and(|a| a.iter().any(|e| !e.is_object()))
    {
        return Err(invalid("OpenAI JSON array inputs must contain objects"));
    }
    // The HTTP port bounds the complete body; the native limit applies to compact JSON.

    let mut todo = vec![(v, 1usize)];
    let mut count = 0usize;
    while let Some((v, depth)) = todo.pop() {
        count = count.saturating_add(1);
        if count > 10_000 || ((v.is_object() || v.is_array()) && depth > 32) {
            return Err(invalid("OpenAI JSON input exceeds depth or value count"));
        }
        let next = depth.saturating_add(1);
        if let Some(items) = v.as_array() {
            todo.extend(items.iter().map(|i| (i, next)));
        }
        if let Some(items) = v.as_object() {
            todo.extend(items.values().map(|i| (i, next)));
        }
    }
    Ok(())
}
