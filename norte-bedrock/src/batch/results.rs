use norte_core::{
    Error, Result,
    batch::{ItemId, ItemOutcome, ItemResult, decode_jsonl},
};
use serde::Deserialize;

/// The caller selects the exact native output DTO for its model invocation.
/// Decode caller-supplied S3 output JSONL with stable `recordId` keys.
///
/// # Errors
///
/// Rejects ambiguous outcomes and malformed or duplicate records.
pub fn decode_results<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<Vec<ItemResult<T>>> {
    decode_jsonl(bytes, decode_record)
}

/// Decode one native record for use with the bounded streaming JSONL reader.
///
/// # Errors
///
/// Returns an error for malformed or ambiguous native records.
pub fn decode_record<T: serde::de::DeserializeOwned>(line: &[u8]) -> Result<ItemResult<T>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Row<T> {
        record_id: String,
        model_output: Option<T>,
        error: Option<Failure>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Failure {
        error_code: i64,
        error_message: String,
    }
    let row: Row<T> = serde_json::from_slice(line)?;
    let outcome = match (row.model_output, row.error) {
        (Some(value), None) => ItemOutcome::Succeeded(value),
        (None, Some(e)) => ItemOutcome::Failed {
            code: e.error_code.to_string(),
            message: e.error_message,
        },
        _ => return Err(Error::Codec("expected exactly one output or error".into())),
    };
    Ok(ItemResult {
        id: ItemId::new(row.record_id)?,
        outcome,
    })
}
