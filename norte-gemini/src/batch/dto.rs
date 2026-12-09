//! Administrative operation fields, distinct from opaque model-generated content.
use super::results::Outcome;
use serde::Deserialize;
#[derive(Deserialize)]
pub(super) struct Operation {
    pub name: String,
    pub metadata: Option<Metadata>,
    pub response: Option<Destination>,
    pub error: Option<Rpc>,
}
#[derive(Deserialize)]
pub(super) struct Rpc {
    pub code: Option<i64>,
}
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct Metadata {
    pub state: Option<String>,
    pub batch_stats: Option<Stats>,
}
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct Stats {
    #[serde(rename = "requestCount")]
    pub total: Option<Count>,
    #[serde(rename = "successfulRequestCount")]
    pub succeeded: Option<Count>,
    #[serde(rename = "failedRequestCount")]
    pub failed: Option<Count>,
}
#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Count {
    Number(u64),
    String(String),
}
impl Count {
    pub fn value(&self) -> norte_core::Result<u64> {
        match self {
            Self::Number(n) => Ok(*n),
            Self::String(n) => n
                .parse()
                .map_err(|_| norte_core::Error::Codec("invalid batch item count".into())),
        }
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Destination {
    pub responses_file: Option<String>,
    pub inlined_responses: Option<Inline>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Inline {
    pub inlined_responses: Vec<Row>,
}
#[derive(Deserialize)]
pub(super) struct Row {
    pub metadata: Correlation,
    #[serde(flatten)]
    pub outcome: Outcome,
}
#[derive(Deserialize)]
pub(super) struct Correlation {
    pub key: String,
}
