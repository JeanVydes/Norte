use std::collections::BTreeSet;

use norte_core::{
    ContinuityAdapter, ContinuityFragment, ContinuityScope, ContinuitySemantics, ContinuityToken,
    Error, Message, ModelRef, Part, ReplayDecision, Result, WireFamily,
};
use norte_http::{Quirk, Quirks};

mod payload;

use payload::merged;
use serde_json::Value;

/// The token schema version this adapter writes and understands.
pub(crate) const SCHEMA_VERSION: u16 = 1;

/// Continuity interpreted by the `OpenAI` adapters.
///
/// The opaque payload is the `JSON` of the vendor state that must be resent
/// verbatim: a reasoning item with its `encrypted_content`, or a function-call
/// item's vendor id. Building and replaying are pure `JSON` operations, so the
/// bytes are stable across turns and never disturb the cached prefix.
#[derive(Clone, Debug)]
pub struct OpenAiContinuity {
    family: WireFamily,
    model: ModelRef,
    /// When this wire needs earlier reasoning sent back, if it deviates from the
    /// reference wire's "output only" rule.
    replay: Option<norte_http::ReasoningReplay>,
}

impl OpenAiContinuity {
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

    /// Wraps a vendor `JSON` value as a `Replace` fragment bound to this model.
    ///
    /// # Errors
    ///
    /// Returns a codec error when the value cannot be encoded.
    pub fn fragment(&self, wire: &Value) -> Result<ContinuityFragment> {
        let bytes = serde_json::to_vec(wire)?;
        Ok(ContinuityFragment::new(
            self.family.clone(),
            ContinuityScope::Exact(self.model.clone()),
            SCHEMA_VERSION,
            ContinuitySemantics::Replace,
            bytes,
        ))
    }

    /// Decodes a token back into the vendor `JSON` it was built from.
    ///
    /// # Errors
    ///
    /// Returns a codec error for incompatible metadata or invalid JSON.
    pub fn decode(&self, token: &ContinuityToken) -> Result<Value> {
        if !self.accepts(&token.family, &token.scope, token.schema_version) {
            return Err(Error::Codec("incompatible OpenAI continuity token".into()));
        }
        serde_json::from_slice(token.payload()).map_err(Error::from)
    }

    fn accepts(&self, family: &WireFamily, scope: &ContinuityScope, version: u16) -> bool {
        family == &self.family
            && version == SCHEMA_VERSION
            && matches!(scope, ContinuityScope::Exact(model) if model == &self.model)
    }
}
impl ContinuityAdapter for OpenAiContinuity {
    fn build(&self, wire: &Value) -> Result<ContinuityToken> {
        let payload = serde_json::to_vec(wire)?;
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
        if !self.accepts(&fragment.family, &fragment.scope, fragment.schema_version)
            || base.as_ref().is_some_and(|token| {
                !self.accepts(&token.family, &token.scope, token.schema_version)
            })
        {
            return Err(Error::Codec(
                "incompatible OpenAI continuity fragment or base".into(),
            ));
        }
        let payload = match fragment.semantics {
            ContinuitySemantics::Append => {
                let mut bytes = base
                    .map(|token| token.payload().to_vec())
                    .unwrap_or_default();
                bytes.extend_from_slice(&fragment.bytes);
                bytes
            }
            _ => {
                // A replace keeps what the base held that the fragment does not
                // name: a vendor sends the call id in one chunk and its opaque
                // signature in another, and the later one must not erase the
                // earlier.
                merged(base.as_ref(), &fragment.bytes)?
            }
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
        // Two questions, answered separately: may this material go to that
        // model at all, and does this conversation need its reasoning back.
        // A wire that needs reasoning cannot make a token from another model
        // compatible, so the scope decides first.
        match ReplayDecision::default_for(target, token) {
            ReplayDecision::Replay
                if self.accepts(&token.family, &token.scope, token.schema_version) =>
            {
                ReplayDecision::Replay
            }
            _ if mid_tool_loop(history) => ReplayDecision::Block(BLOCK_REASON.to_owned()),
            _ => ReplayDecision::Drop,
        }
    }
}

/// A call the model made but no result answers: dropping the token here would
/// leave the vendor with a tool call it considers open, and it would reject the
/// turn, so the adapter refuses it rather than sending a request known to be
/// rejected (FR-CONT-2, FR-CONT-4). A call that a result already answers is a
/// finished turn and must not block a replay.
const BLOCK_REASON: &str =
    "cannot replay vendor continuity across models while a tool result is pending";

fn mid_tool_loop(history: &[Message]) -> bool {
    let mut called = BTreeSet::new();
    let mut answered = BTreeSet::new();
    for message in history {
        for part in &message.parts {
            match part {
                Part::ToolCall(call) => {
                    called.insert(call.call_id);
                }
                Part::ToolResult(result) => {
                    answered.insert(result.call_id);
                }
                _ => {}
            }
        }
    }
    called.difference(&answered).next().is_some() || answered.difference(&called).next().is_some()
}

#[cfg(test)]
#[path = "continuity_tests.rs"]
mod tests;
