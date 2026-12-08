//! Continuity interpreted by the `Bedrock` adapter.
//!
//! `Converse` gives back opaque material that must be resent unchanged: a
//! signed reasoning block, a redacted one, and the vendor id of a tool call.
//! Each is kept in a token bound to the exact model that produced it, because a
//! signature from one model is not a signature another one accepts.
//!
//! A signed reasoning block is special: the vendor requires its text and its
//! signature together, unmodified. So the token keeps the whole block, not one
//! field of it, and a fragment that carries only a later field is merged into
//! what the block already holds.

mod payload;
mod replay;

use norte_core::{
    ContinuityAdapter, ContinuityFragment, ContinuityScope, ContinuitySemantics, ContinuityToken,
    Error, Message, ModelRef, ReplayDecision, Result, WireFamily,
};
use norte_http::{Quirk, Quirks};

pub use payload::BedrockContinuityPayload;

/// The token schema version this adapter writes and understands.
pub(crate) const SCHEMA_VERSION: u16 = 1;

/// Continuity interpreted by the `Bedrock` adapter.
#[derive(Clone, Debug)]
pub struct BedrockContinuity {
    family: WireFamily,
    model: ModelRef,
    replay: Option<norte_http::ReasoningReplay>,
}

impl BedrockContinuity {
    /// An adapter for `family`, whose exact-scope tokens are bound to `model`.
    #[must_use]
    pub fn new(family: WireFamily, model: ModelRef) -> Self {
        Self {
            family,
            model,
            replay: None,
        }
    }

    /// The same adapter, honouring the wire's reasoning replay rule.
    #[must_use]
    pub fn with_quirks(mut self, quirks: &Quirks) -> Self {
        self.replay = quirks.iter().find_map(|quirk| match quirk {
            Quirk::ReasoningReplay(replay) => Some(*replay),
            _ => None,
        });
        self
    }

    /// The wire family whose state this adapter interprets.
    #[must_use]
    pub fn family(&self) -> &WireFamily {
        &self.family
    }

    /// Wraps one vendor payload as a fragment bound to this model.
    ///
    /// # Errors
    ///
    /// Returns a codec error when the payload cannot be encoded.
    pub fn fragment(
        &self,
        payload: &BedrockContinuityPayload,
        semantics: ContinuitySemantics,
    ) -> Result<ContinuityFragment> {
        Ok(ContinuityFragment::new(
            self.family.clone(),
            ContinuityScope::Exact(self.model.clone()),
            SCHEMA_VERSION,
            semantics,
            payload.encode()?,
        ))
    }

    /// Decodes a token back into the payload it was built from.
    ///
    /// # Errors
    ///
    /// Returns a codec error when the payload is not one this adapter wrote.
    pub fn decode(&self, token: &ContinuityToken) -> Result<BedrockContinuityPayload> {
        BedrockContinuityPayload::decode(token.payload())
    }
}

impl ContinuityAdapter for BedrockContinuity {
    fn build(&self, wire: &serde_json::Value) -> Result<ContinuityToken> {
        let payload = BedrockContinuityPayload::from_value(wire)?.encode()?;
        Ok(ContinuityToken::new(
            self.family.clone(),
            ContinuityScope::Exact(self.model.clone()),
            SCHEMA_VERSION,
            payload,
        ))
    }

    fn merge(
        &self,
        base: Option<ContinuityToken>,
        fragment: ContinuityFragment,
    ) -> Result<ContinuityToken> {
        if fragment.family != self.family {
            return Err(Error::Codec(
                "bedrock continuity: fragment belongs to another wire family".to_owned(),
            ));
        }
        let payload = match fragment.semantics {
            ContinuitySemantics::Append => {
                let mut merged = base.map_or_else(Vec::new, |token| token.payload().to_vec());
                merged.extend_from_slice(&fragment.bytes);
                merged
            }
            _ => payload::merged(base.as_ref(), &fragment.bytes)?,
        };
        Ok(ContinuityToken::new(
            self.family.clone(),
            ContinuityScope::Exact(self.model.clone()),
            SCHEMA_VERSION,
            payload,
        ))
    }

    fn replay(
        &self,
        target: &ModelRef,
        history: &[Message],
        token: &ContinuityToken,
    ) -> ReplayDecision {
        replay::decide(self.family.as_str(), self.replay, target, history, token)
    }
}
