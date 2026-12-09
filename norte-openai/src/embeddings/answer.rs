//! Reading an embeddings answer: the vector and the usage it reported.
//!
//! A vector arrives as a `JSON` array of numbers or as base64 of little-endian
//! `f32`s, and both widen to the neutral `f32` by contract. A value that is not
//! a finite float is refused: one infinity or `NaN` would poison every distance
//! computed from the vector.

use norte_core::{EmbeddingUsage, Error, Result, VendorUsage};
use serde_json::Value;

/// One vector, as floats: a `JSON` array, or the base64 the wire may send.
///
/// A `JSON` number is an `f64` and an embedding is an `f32` by contract, so the
/// narrowing is the point of the conversion, not an accident of it.
#[allow(
    clippy::cast_possible_truncation,
    reason = "an embedding value is a finite f64 that fits an f32"
)]
pub(super) fn decode_vector(value: &Value) -> Result<Vec<f32>> {
    if let Some(numbers) = value.as_array() {
        return numbers
            .iter()
            .map(|number| {
                let number = number
                    .as_f64()
                    .ok_or_else(|| codec("a vector entry is not a number"))?;
                let narrowed = number as f32;
                if !number.is_finite() || !narrowed.is_finite() {
                    return Err(codec("a vector entry is not a finite float"));
                }
                Ok(narrowed)
            })
            .collect();
    }
    let encoded = value
        .as_str()
        .ok_or_else(|| codec("a vector is neither an array nor a base64 string"))?;
    let bytes = norte_core::wire::base64_decode("openai", encoded)?;
    if bytes.len() % 4 != 0 {
        return Err(codec("a base64 vector is not a whole number of floats"));
    }
    bytes
        .chunks_exact(4)
        .map(|chunk| {
            let word = <[u8; 4]>::try_from(chunk)
                .map_err(|_| codec("a base64 vector is not a whole number of floats"))?;
            let float = f32::from_le_bytes(word);
            if !float.is_finite() {
                return Err(codec(
                    "a base64 vector holds a value that is not a finite float",
                ));
            }
            Ok(float)
        })
        .collect()
}

/// The usage of an embeddings answer, with what the vocabulary does not model
/// kept verbatim.
pub(super) fn decode_usage(value: &Value) -> EmbeddingUsage {
    let mut vendor = VendorUsage::new(value);
    let mut usage = EmbeddingUsage::default();
    usage.input_tokens = vendor.take(&["prompt_tokens"]);
    usage.vendor = vendor.remainder();
    usage
}

/// The error of a malformed answer.
pub(super) fn codec(message: &str) -> Error {
    Error::Codec(format!("openai embeddings: {message}"))
}
