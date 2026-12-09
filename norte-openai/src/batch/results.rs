//! Decode the output/error file after the caller obtains its bytes via Files.
use norte_core::{
    Result,
    batch::{ItemId, ItemOutcome, ItemResult, decode_jsonl},
};
use serde::Deserialize;
use serde_json::value::RawValue;

/// The caller supplies the successful body DTO for the endpoint in its manifest.
/// Correlates native output lines by `custom_id`; preserves successful native
/// response bodies without conflating them with transport or item errors.
///
/// # Errors
///
/// Returns an error on malformed or duplicate results or when a default JSONL limit is exceeded.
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
    struct Line {
        custom_id: String,
        response: Option<Response>,
        error: Option<Diagnostic>,
    }
    #[derive(Deserialize)]
    struct Response {
        status_code: u16,
        body: Box<RawValue>,
    }
    #[derive(Deserialize)]
    struct Diagnostic {
        code: String,
        message: String,
    }
    #[derive(Deserialize)]
    struct ErrorBody {
        error: Message,
    }
    #[derive(Deserialize)]
    struct Message {
        message: String,
    }
    let line: Line = serde_json::from_slice(line)?;
    let outcome = match (line.error, line.response) {
        (Some(e), None) => ItemOutcome::Failed {
            code: e.code,
            message: e.message,
        },
        (None, Some(response)) if (200..300).contains(&response.status_code) => {
            ItemOutcome::Succeeded(serde_json::from_str::<T>(response.body.get())?)
        }
        (None, Some(response)) if (100..=599).contains(&response.status_code) => {
            ItemOutcome::Failed {
                code: response.status_code.to_string(),
                message: serde_json::from_str::<ErrorBody>(response.body.get())
                    .map_or_else(|_| "non-success batch item".to_owned(), |e| e.error.message),
            }
        }
        (None, Some(_)) => {
            return Err(norte_core::Error::Codec(
                "invalid batch result HTTP status".into(),
            ));
        }
        _ => {
            return Err(norte_core::Error::Codec(
                "batch item requires exactly one result or error".into(),
            ));
        }
    };
    Ok(ItemResult {
        id: ItemId::new(line.custom_id)?,
        outcome,
    })
}
