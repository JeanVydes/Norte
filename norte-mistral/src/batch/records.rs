//! Correlated result rows from Mistral's native output and error files.
use norte_core::{
    Error, Result,
    batch::{ItemId, ItemOutcome, ItemResult},
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::value::RawValue;

#[derive(Deserialize)]
struct Row<'a> {
    custom_id: String,
    #[serde(borrow)]
    response: Option<Reply<'a>>,
    error: Option<Diagnostic>,
}

#[derive(Deserialize)]
struct Reply<'a> {
    status_code: u16,
    #[serde(borrow)]
    body: Option<&'a RawValue>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Diagnostic {
    Message(String),
    Object {
        code: Option<String>,
        message: String,
    },
}

impl Diagnostic {
    fn parts(self) -> (Option<String>, String) {
        match self {
            Self::Message(message) => (None, message),
            Self::Object { code, message } => (code, message),
        }
    }
}

/// Decode a native output line using the response type of the submitted endpoint.
///
/// # Errors
/// Rejects invalid correlation, ambiguous outcomes, invalid status, or a
/// successful reply without a non-null body matching `T`.
pub fn decode_record<T: DeserializeOwned>(line: &[u8]) -> Result<ItemResult<T>> {
    let row: Row = serde_json::from_slice(line)?;
    let id = ItemId::new(row.custom_id)?;
    let outcome = match (row.response, row.error) {
        (Some(reply), None) => reply.outcome()?,
        (None, Some(error)) => {
            let (code, message) = error.parts();
            ItemOutcome::Failed {
                code: code.unwrap_or_else(|| "provider_error".into()),
                message,
            }
        }
        _ => {
            return Err(Error::Codec(
                "expected one Mistral batch response or error".into(),
            ));
        }
    };
    Ok(ItemResult { id, outcome })
}

impl Reply<'_> {
    fn outcome<T: DeserializeOwned>(self) -> Result<ItemOutcome<T>> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Failure {
            Wrapped { error: Diagnostic },
            Native(Diagnostic),
        }
        match self.status_code {
            200..=299 => {
                let body = self
                    .body
                    .ok_or_else(|| Error::Codec("missing Mistral result body".into()))?;
                Ok(ItemOutcome::Succeeded(serde_json::from_str(body.get())?))
            }
            status @ 100..=599 => {
                let (code, message) = self
                    .body
                    .and_then(|body| serde_json::from_str::<Failure>(body.get()).ok())
                    .map_or_else(
                        || (None, "non-success batch response".into()),
                        |failure| match failure {
                            Failure::Native(error) | Failure::Wrapped { error } => error.parts(),
                        },
                    );
                Ok(ItemOutcome::Failed {
                    code: code.unwrap_or_else(|| status.to_string()),
                    message,
                })
            }
            _ => Err(Error::Codec("invalid Mistral result HTTP status".into())),
        }
    }
}
