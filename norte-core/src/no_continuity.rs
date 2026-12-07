//! The continuity of a wire that has none: an embedding call carries no
//! conversation to continue, so every operation on it is refused.
//!
//! It exists because the shared adapter surface asks for a continuity on every
//! wire, and a `None` in its place would push an option into every caller for a
//! case that never happens.

use serde_json::Value;

use crate::ReplayDecision;
use crate::domain::continuity::{ContinuityFragment, ContinuityToken};
use crate::domain::message::Message;
use crate::error::{Error, Result};
use crate::id::ModelRef;
use crate::model::ContinuityAdapter;

/// A continuity that interprets nothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoContinuity;

impl ContinuityAdapter for NoContinuity {
    fn build(&self, _wire: &Value) -> Result<ContinuityToken> {
        Err(refused())
    }

    fn merge(
        &self,
        _base: Option<ContinuityToken>,
        _fragment: ContinuityFragment,
    ) -> Result<ContinuityToken> {
        Err(refused())
    }

    fn replay(
        &self,
        _target: &ModelRef,
        _history: &[Message],
        _token: &ContinuityToken,
    ) -> ReplayDecision {
        ReplayDecision::Drop
    }
}

/// The one error of an operation a wire without continuity cannot do.
fn refused() -> Error {
    Error::InvalidInput(
        "this wire has no continuity: it carries no conversation to continue".to_owned(),
    )
}

#[cfg(test)]
#[path = "../tests/unit/no_continuity/tests.rs"]
mod tests;
