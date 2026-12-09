//! Native, pre-inference input token counts; never an estimate or billed usage.
use crate::{ModelRef, ModelRequest, Result};

/// A model-bound provider counting endpoint. A successful zero is a real count;
/// lack of a native capability is not represented by zero.
#[async_trait::async_trait]
pub trait TokenCounter: Send + Sync {
    /// The exact model whose tokenizer evaluates the input.
    fn count_model(&self) -> &ModelRef;

    /// Count the structured inference input without issuing an inference request.
    ///
    /// # Errors
    ///
    /// Returns an error for mismatched models, unsupported inputs or provider failures.
    async fn count_input_tokens(&self, request: &ModelRequest) -> Result<u64>;
}

/// Reject routing a count through another model's tokenizer.
///
/// # Errors
///
/// Returns invalid input if the complete model references differ.
pub fn validate_model(expected: &ModelRef, request: &ModelRequest) -> Result<()> {
    if expected != &request.model {
        return Err(crate::Error::InvalidInput(
            "token counter belongs to another model".into(),
        ));
    }
    Ok(())
}
