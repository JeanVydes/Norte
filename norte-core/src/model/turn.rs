//! Per-turn overrides, layered least-to-most specific.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::capability::ReasoningRequest;
use crate::id::{ToolName, VendorExtensionKey};
use crate::model::GenerationParams;

/// Per-turn request overrides (FR-ENG-7).
///
/// Layered least-to-most specific — engine defaults ← session defaults ← turn
/// overrides — and merged per field: a field set here replaces that field only;
/// an unset field inherits from the layer below. The effective options are
/// exactly what the adapter receives (FR-ENG-9).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TurnOptions {
    /// Generation-parameter overrides; unset fields inherit.
    #[serde(default, skip_serializing_if = "GenerationParams::is_default")]
    pub params: GenerationParams,
    /// Reasoning override; `None` inherits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<ReasoningRequest>,
    /// Exposed tool subset by name; `None` exposes every registered tool
    /// (FR-ENG-8). Order is canonicalized at request time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<ToolName>>,
    /// Vendor request extras, keyed `<wire-family>:<field>` (for example
    /// `google.gemini:safetySettings`). The adapter whose wire family matches
    /// splices the field into its request body; a path that collides with
    /// adapter-owned state is a typed capability error (Section 12).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: BTreeMap<VendorExtensionKey, Value>,
}

impl TurnOptions {
    /// True when the options change nothing relative to the layer below.
    #[must_use]
    pub fn is_default(&self) -> bool {
        self.params.is_default()
            && self.reasoning.is_none()
            && self.tools.is_none()
            && self.extensions.is_empty()
    }

    /// Overlays `self` on `base`: set fields win, unset fields inherit.
    #[must_use]
    pub fn over(&self, base: &Self) -> Self {
        let mut extensions = base.extensions.clone();
        extensions.extend(self.extensions.clone());
        Self {
            params: self.params.over(&base.params),
            reasoning: self.reasoning.or(base.reasoning),
            tools: self.tools.clone().or_else(|| base.tools.clone()),
            extensions,
        }
    }
}
