//! Correlated result rows from Voyage's native output and error files.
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
struct Diagnostic {
    code: String,
    message: String,
}

#[derive(Deserialize)]
struct Reply<'a> {
    status_code: u16,
    #[serde(borrow)]
    body: Option<&'a RawValue>,
    message: Option<String>,
}

/// Decode a Voyage result line into the successful endpoint's response type.
/// An execution error carries its diagnostic alongside the HTTP status; a
/// batch-level row error carries its own code and message instead.
///
/// # Errors
/// Rejects malformed or ambiguous rows, invalid status or correlation, and
/// missing, null, or incompatible successful bodies.
pub fn decode_record<T: DeserializeOwned>(line: &[u8]) -> Result<ItemResult<T>> {
    let row: Row = serde_json::from_slice(line)?;
    let id = ItemId::new(row.custom_id)?;
    let outcome = match (row.response, row.error) {
        (Some(reply), None) => match reply.status_code {
            200..=299 => {
                let body = reply
                    .body
                    .ok_or_else(|| Error::Codec("missing Voyage result body".into()))?;
                ItemOutcome::Succeeded(serde_json::from_str(body.get())?)
            }
            status @ 100..=599 => ItemOutcome::Failed {
                code: status.to_string(),
                message: reply
                    .message
                    .unwrap_or_else(|| "non-success batch response".into()),
            },
            _ => return Err(Error::Codec("invalid Voyage result HTTP status".into())),
        },
        (None, Some(Diagnostic { code, message })) => ItemOutcome::Failed { code, message },
        _ => {
            return Err(Error::Codec(
                "expected one Voyage batch response or error".into(),
            ));
        }
    };
    Ok(ItemResult { id, outcome })
}
