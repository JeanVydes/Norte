//! Native text classification. Labels are provider configuration, not options supplied in a prompt.
use crate::assessment_rows::Rows;
use crate::{assessment_chat::NativeMessage, assessment_rows::Request};
use norte_core::{
    ModelRef, Result,
    classification::{ClassificationInput, ClassificationResponse, Classifier},
};
use norte_http::Endpoint;
use norte_http::ported::binding::JsonBinding;
use serde::Serialize;
#[derive(Serialize)]
#[serde(untagged)]
enum Input<'a> {
    Texts(&'a [String]),
    Chats(Vec<Conversation<'a>>),
}
#[derive(Serialize)]
struct Conversation<'a> {
    messages: Vec<NativeMessage<'a>>,
}
use std::collections::BTreeMap;

/// The Mistral classifications wire, bound to a host-selected classifier.
pub struct MistralClassifier(JsonBinding);
impl MistralClassifier {
    /// Require a native classifications endpoint.
    ///
    /// # Errors
    /// Returns a capability error when the profile has no classification route.
    pub fn new(binding: JsonBinding) -> Result<Self> {
        binding.check_wire_family(&[crate::WIRE_CLASSIFICATION])?;
        binding
            .check(Endpoint::Classification)
            .or_else(|_| binding.check(Endpoint::ChatClassification))?;
        Ok(Self(binding))
    }
}
#[derive(serde::Deserialize)]
struct Target {
    scores: BTreeMap<String, f64>,
}
#[async_trait::async_trait]
impl Classifier for MistralClassifier {
    fn reference(&self) -> &ModelRef {
        self.0.reference()
    }
    async fn classify(&self, input: ClassificationInput<'_>) -> Result<ClassificationResponse> {
        let (endpoint, items, n) = match input {
            ClassificationInput::Texts(values) => {
                self.0
                    .bound(norte_core::assessment::text_sample_bytes(values)?)?;
                (Endpoint::Classification, Input::Texts(values), values.len())
            }
            ClassificationInput::Chats(chats) => {
                let wrapped: Vec<_> = crate::assessment_chat::messages(&self.0, chats)?
                    .into_iter()
                    .map(|messages| Conversation { messages })
                    .collect();
                (
                    Endpoint::ChatClassification,
                    Input::Chats(wrapped),
                    chats.len(),
                )
            }
        };
        let rows: Rows<BTreeMap<String, Target>> = self
            .0
            .post(
                endpoint,
                &Request {
                    model: self.0.reference().model.as_str(),
                    input: items,
                },
                self.0.byte_limit(),
            )
            .await?;
        rows.check(n)?;
        Ok(ClassificationResponse {
            id: rows.id,
            model: rows.model,
            usage: rows.usage.map(Into::into),
            results: rows
                .results
                .into_iter()
                .map(|targets| {
                    targets
                        .into_iter()
                        .map(|(name, target)| (name, target.scores))
                        .collect()
                })
                .collect(),
        })
    }
}
