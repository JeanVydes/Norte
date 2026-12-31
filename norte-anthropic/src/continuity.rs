use std::collections::BTreeSet;

use norte_core::{
    ContinuityAdapter, ContinuityFragment, ContinuityScope, ContinuitySemantics, ContinuityToken,
    Error, Message, ModelRef, Part, ReplayDecision, Result, WireFamily,
};
use serde_json::Value;

/// The token schema version this adapter writes and understands.
pub(crate) const SCHEMA_VERSION: u16 = 1;

/// Continuity interpreted by the `Anthropic` adapter.
///
/// The opaque payload is the `JSON` of the vendor state that must be resent
/// verbatim: a thinking block with its signature, a redacted thinking block, or
/// a tool-use id. Building and replaying are pure `JSON` operations, so the
/// bytes are stable across turns and never disturb the cached prefix.
#[derive(Clone, Debug)]
pub struct AnthropicContinuity {
    family: WireFamily,
    model: ModelRef,
}

impl AnthropicContinuity {
    /// An adapter for `family`, whose exact-scope tokens are bound to `model`.
    #[must_use]
    pub fn new(family: WireFamily, model: ModelRef) -> Self {
        Self { family, model }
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
    pub fn fragment(&self, wire: &impl serde::Serialize) -> Result<ContinuityFragment> {
        let bytes = serde_json::to_vec(wire)?;
        Ok(ContinuityFragment::new(
            self.family.clone(),
            ContinuityScope::Exact(self.model.clone()),
            SCHEMA_VERSION,
            ContinuitySemantics::Replace,
            bytes,
        ))
    }

    /// Decodes a token back into the vendor `JSON` it was built from after
    /// verifying its wire family, schema version, and scope match this adapter.
    ///
    /// # Errors
    ///
    /// Returns a codec error when the token belongs to another wire, schema
    /// version, or model scope, or when its payload is not valid `JSON`.
    pub fn decode(&self, token: &ContinuityToken) -> Result<Value> {
        if token.family != self.family {
            return Err(Error::Codec(format!(
                "anthropic continuity: token belongs to wire `{}`, expected `{}`",
                token.family, self.family
            )));
        }
        if token.schema_version != SCHEMA_VERSION {
            return Err(Error::Codec(format!(
                "anthropic continuity: unsupported schema version {}",
                token.schema_version
            )));
        }
        let scope_ok = matches!(
            &token.scope,
            ContinuityScope::Any
                | ContinuityScope::Exact(_) if matches!(&token.scope, ContinuityScope::Any)
                    || matches!(&token.scope, ContinuityScope::Exact(m) if *m == self.model)
        );
        if !scope_ok {
            return Err(Error::Codec(
                "anthropic continuity: token scope does not match the bound model".to_owned(),
            ));
        }
        serde_json::from_slice(token.payload()).map_err(Error::from)
    }
}

impl ContinuityAdapter for AnthropicContinuity {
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
        if fragment.family != self.family {
            return Err(Error::Codec(
                "anthropic continuity: fragment belongs to another wire family".to_owned(),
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
            _ => fragment.bytes,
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
        match ReplayDecision::default_for(target, token) {
            ReplayDecision::Replay
                if token.family == self.family && token.schema_version == SCHEMA_VERSION =>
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
mod tests {
    use norte_core::{CallId, Role, ToolCallPart, ToolResultPart};

    use super::*;

    fn model_ref(provider: &str, model: &str) -> ModelRef {
        ModelRef::new(
            provider.parse().expect("provider"),
            model.parse().expect("model"),
        )
    }

    fn continuity() -> AnthropicContinuity {
        AnthropicContinuity::new(
            WireFamily::new(crate::WIRE_MESSAGES).expect("family"),
            model_ref("anthropic", "claude-sonnet-4-5"),
        )
    }

    fn token(provider: &str, model: &str) -> ContinuityToken {
        ContinuityToken::new(
            WireFamily::new(crate::WIRE_MESSAGES).expect("family"),
            ContinuityScope::Exact(model_ref(provider, model)),
            1,
            b"opaque".to_vec(),
        )
    }

    #[test]
    fn an_exact_token_replays_for_its_own_model() {
        let decision = continuity().replay(
            &model_ref("anthropic", "claude-sonnet-4-5"),
            &[],
            &token("anthropic", "claude-sonnet-4-5"),
        );
        assert_eq!(decision, ReplayDecision::Replay);
    }

    #[test]
    fn a_non_replayable_token_outside_a_tool_loop_is_dropped() {
        let decision = continuity().replay(
            &model_ref("anthropic", "claude-opus-4-1"),
            &[Message::user("hello")],
            &token("anthropic", "claude-sonnet-4-5"),
        );
        assert_eq!(decision, ReplayDecision::Drop);
    }

    #[test]
    fn a_result_without_its_call_blocks_instead_of_dropping_tokens() {
        // The call the result answers is not in the history, so the vendor
        // would see a result it cannot place: refuse rather than drop.
        let history = vec![Message::tool(vec![ToolResultPart::text(
            CallId::new(),
            "ok",
        )])];
        let decision = continuity().replay(
            &model_ref("anthropic", "claude-opus-4-1"),
            &history,
            &token("anthropic", "claude-sonnet-4-5"),
        );
        assert!(matches!(decision, ReplayDecision::Block(_)));
    }

    #[test]
    fn a_finished_tool_turn_drops_instead_of_blocking() {
        // A committed turn: the call and its result are both present, the model
        // answered, and the session was resumed. Nothing is owed, so a stale
        // token is dropped rather than blocking the whole resume.
        let call = CallId::new();
        let history = vec![
            Message::user("read a.txt"),
            Message::new(
                Role::Assistant,
                vec![Part::ToolCall(ToolCallPart {
                    call_id: call,
                    name: "read".parse().expect("tool name"),
                    arguments: serde_json::json!({ "path": "a.txt" }),
                    continuity: None,
                })],
            ),
            Message::tool(vec![ToolResultPart::text(call, "contents")]),
            Message::assistant("done"),
        ];
        let decision = continuity().replay(
            &model_ref("anthropic", "claude-opus-4-1"),
            &history,
            &token("anthropic", "claude-sonnet-4-5"),
        );
        assert_eq!(decision, ReplayDecision::Drop);
    }

    #[test]
    fn a_foreign_family_or_schema_blocks_mid_tool_loop_and_drops_otherwise() {
        let model = model_ref("anthropic", "claude-sonnet-4-5");
        let foreign_family = ContinuityToken::new(
            WireFamily::new("other.wire").expect("family"),
            ContinuityScope::Exact(model.clone()),
            SCHEMA_VERSION,
            b"opaque".to_vec(),
        );
        let wrong_schema = ContinuityToken::new(
            WireFamily::new(crate::WIRE_MESSAGES).expect("family"),
            ContinuityScope::Exact(model.clone()),
            SCHEMA_VERSION + 1,
            b"opaque".to_vec(),
        );
        let open_loop = vec![Message::tool(vec![ToolResultPart::text(
            CallId::new(),
            "ok",
        )])];
        for tok in [&foreign_family, &wrong_schema] {
            assert_eq!(
                continuity().replay(&model, &[Message::user("hi")], tok),
                ReplayDecision::Drop
            );
            assert!(matches!(
                continuity().replay(&model, &open_loop, tok),
                ReplayDecision::Block(_)
            ));
        }
    }
}
