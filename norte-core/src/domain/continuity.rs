use std::fmt::{Debug, Formatter};

use serde::{Deserialize, Serialize};

use crate::domain::part::Part;
use crate::id::{ModelRef, ProviderId, WireFamily};

/// How widely a continuity token may be replayed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "scope")]
#[non_exhaustive]
pub enum ContinuityScope {
    /// Bound to one exact provider/model pair.
    Exact(ModelRef),
    /// Bound to a model family within one provider.
    ModelFamily {
        /// The provider the family belongs to.
        provider: ProviderId,
        /// The family name, as the wire spells it.
        family: String,
    },
    /// Bound to one provider, across models.
    Provider(ProviderId),
    /// Replayable anywhere the payload is accepted.
    Any,
}

/// Opaque vendor state that must be sent back unchanged for the next request to
/// be valid.
///
/// Core never inspects the payload. Adapters build, merge and decide replay.
/// The payload is sensitive: debug output reports only its length, and events
/// never carry it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContinuityToken {
    /// The wire family that produced it.
    pub family: WireFamily,
    /// How widely it may be replayed.
    pub scope: ContinuityScope,
    /// The version of the payload's format.
    pub schema_version: u16,
    #[serde(with = "crate::codec::bytes_base64")]
    payload: Vec<u8>,
}

impl ContinuityToken {
    /// A token for `family`, scoped and versioned, wrapping the payload.
    #[must_use]
    pub fn new(
        family: WireFamily,
        scope: ContinuityScope,
        schema_version: u16,
        payload: Vec<u8>,
    ) -> Self {
        Self {
            family,
            scope,
            schema_version,
            payload,
        }
    }

    /// Adapter-only access to the opaque payload.
    #[must_use]
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }

    /// How many bytes the payload has.
    #[must_use]
    pub fn len(&self) -> usize {
        self.payload.len()
    }

    /// Whether the payload is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.payload.is_empty()
    }
}

impl Debug for ContinuityToken {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContinuityToken")
            .field("family", &self.family)
            .field("scope", &self.scope)
            .field("schema_version", &self.schema_version)
            .field("payload_len", &self.payload.len())
            .finish()
    }
}

/// How a fragment's bytes combine with the token they target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ContinuitySemantics {
    /// The bytes follow what the token already holds.
    Append,
    /// The bytes replace what the token already holds.
    Replace,
}

/// One streamed contribution to a continuity token.
///
/// Like [`ContinuityToken`], its payload is sensitive: the derived `Debug`
/// would print the opaque bytes into a log, so it is written by hand and
/// reports their length instead. Serialization stays derived, because a
/// consumer may have to carry or persist the fragment.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContinuityFragment {
    /// The wire family that produced it.
    pub family: WireFamily,
    /// How widely the token it belongs to may be replayed.
    pub scope: ContinuityScope,
    /// The version of the payload's format.
    pub schema_version: u16,
    /// How the bytes combine with the token.
    pub semantics: ContinuitySemantics,
    /// The fragment's payload.
    #[serde(with = "crate::codec::bytes_base64")]
    pub bytes: Vec<u8>,
}

impl ContinuityFragment {
    /// A fragment with its scope, versioning and semantics.
    #[must_use]
    pub fn new(
        family: WireFamily,
        scope: ContinuityScope,
        schema_version: u16,
        semantics: ContinuitySemantics,
        bytes: Vec<u8>,
    ) -> Self {
        Self {
            family,
            scope,
            schema_version,
            semantics,
            bytes,
        }
    }

    /// How many bytes the fragment has.
    #[must_use]
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    /// Whether the fragment is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
}

impl Debug for ContinuityFragment {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContinuityFragment")
            .field("family", &self.family)
            .field("scope", &self.scope)
            .field("schema_version", &self.schema_version)
            .field("semantics", &self.semantics)
            .field("bytes_len", &self.bytes.len())
            .finish()
    }
}

/// What to do with one continuity token when replaying history into a target
/// model.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReplayDecision {
    /// Send the token back unchanged.
    Replay,
    /// Leave the token out of the request.
    Drop,
    /// Replace the part the token is attached to with a downgraded form.
    Downgrade(Box<Part>),
    /// Refuse to send a request known to be rejected.
    Block(String),
}

impl ReplayDecision {
    /// The default policy: exact model replays, anything else drops.
    ///
    /// Adapters override this with their own table where dropping would make
    /// the vendor reject the request.
    #[must_use]
    pub fn default_for(target: &ModelRef, token: &ContinuityToken) -> Self {
        match &token.scope {
            ContinuityScope::Exact(model) if model == target => Self::Replay,
            ContinuityScope::Any => Self::Replay,
            ContinuityScope::Exact(_)
            | ContinuityScope::ModelFamily { .. }
            | ContinuityScope::Provider(_) => Self::Drop,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn token(scope: ContinuityScope) -> ContinuityToken {
        ContinuityToken::new(
            WireFamily::new("test.wire").expect("family"),
            scope,
            1,
            b"opaque".to_vec(),
        )
    }

    #[test]
    fn debug_redacts_payload() {
        let token = token(ContinuityScope::Any);
        let rendered = format!("{token:?}");
        assert!(rendered.contains("payload_len"));
        assert!(!rendered.contains("opaque"));
    }

    #[test]
    fn a_fragment_redacts_its_bytes_too() {
        let fragment = ContinuityFragment::new(
            WireFamily::new("test.wire").expect("family"),
            ContinuityScope::Any,
            1,
            ContinuitySemantics::Append,
            b"secret-opaque".to_vec(),
        );
        let rendered = format!("{fragment:?}");
        assert!(rendered.contains("bytes_len"), "{rendered}");
        assert!(!rendered.contains("secret-opaque"), "{rendered}");
        // It still crosses a wire: the payload is serialized, only not printed.
        let json = serde_json::to_string(&fragment).expect("serialize");
        assert!(json.contains("c2VjcmV0LW9wYXF1ZQ=="), "{json}");
    }

    #[test]
    fn exact_scope_replays_only_for_the_same_model() {
        let model = ModelRef::new(
            "anthropic".parse().expect("provider"),
            "claude-sonnet-4-5".parse().expect("model"),
        );
        let other = ModelRef::new(
            "anthropic".parse().expect("provider"),
            "claude-opus-4-1".parse().expect("model"),
        );
        let token = token(ContinuityScope::Exact(model.clone()));
        assert_eq!(
            ReplayDecision::default_for(&model, &token),
            ReplayDecision::Replay
        );
        assert_eq!(
            ReplayDecision::default_for(&other, &token),
            ReplayDecision::Drop
        );
    }
}
