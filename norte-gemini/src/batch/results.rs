//! Decode Gemini-generated batch output, without downloading any returned URL.
use crate::generate::output::Generated;
use norte_core::{
    Error, Result,
    batch::{ItemId, ItemOutcome, ItemResult},
    wire::present,
};

/// Decode a single Gemini Files batch output record for the bounded stream reader.
///
/// # Errors
///
/// Rejects missing keys or an ambiguous result/error union.
pub fn decode_record(line: &[u8]) -> Result<ItemResult<Generated>> {
    #[derive(serde::Deserialize)]
    struct Row {
        key: String,
        #[serde(flatten)]
        outcome: Outcome,
    }
    let row: Row = serde_json::from_slice(line)?;
    Ok(ItemResult {
        id: ItemId::new(row.key)?,
        outcome: row.outcome.decode()?,
    })
}
#[derive(serde::Deserialize)]
pub(super) struct Outcome {
    #[serde(default, deserialize_with = "present")]
    response: Option<Generated>,
    #[serde(default, deserialize_with = "present")]
    error: Option<Diagnostic>,
}
#[derive(serde::Deserialize)]
struct Diagnostic {
    code: i64,
    #[serde(default)]
    message: String,
}
impl Outcome {
    pub(super) fn decode(self) -> Result<ItemOutcome<Generated>> {
        match (self.response, self.error) {
            (Some(body), None) => Ok(ItemOutcome::Succeeded(body)),
            (None, Some(e)) => Ok(ItemOutcome::Failed {
                code: e.code.to_string(),
                message: e.message,
            }),
            _ => Err(Error::Codec("expected one inline response or error".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn null_and_scalar_results_never_become_success_or_hide_an_error() {
        for row in [
            r#"{"key":"a","response":null}"#,
            r#"{"key":"a","response":17}"#,
            r#"{"key":"a","response":{},"error":{"code":3}}"#,
        ] {
            assert!(decode_record(row.as_bytes()).is_err());
        }
        assert!(decode_record(br#"{"key":"a","response":{"candidates":[]}}"#).is_ok());
    }
}
