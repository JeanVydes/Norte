//! Tool calls as they stream in.
//!
//! A call arrives across several chunks: the first carries its id and name, the
//! rest carry fragments of its arguments. The decoder keys each call so the
//! fragments land on the same neutral call id, and the vendor id survives in
//! continuity so a later turn can spell it again.
//!
//! The key is the chunk's `index` when it has one. A vendor may omit it (one
//! call per chunk, the id repeated instead), and then the vendor id is the key,
//! with a fresh one for a call that has neither.

use std::collections::BTreeMap;

use norte_core::{CallId, Result, StreamEvent};
use serde_json::Value;

use crate::continuity::OpenAiContinuity;
use crate::json::opt_str;

/// The part index tool calls start from, well clear of text and reasoning.
pub(super) const TOOL_BASE: u32 = 1000;
/// The part index of the deprecated `function_call` shape.
pub(super) const FUNCTION_CALL_INDEX: u32 = TOOL_BASE - 1;

/// What a call has said so far.
#[derive(Clone, Debug)]
struct ToolState {
    call_id: CallId,
    named: bool,
}

/// Tracks the deprecated `function_call` delta shape, which carries no id.
#[derive(Clone, Debug)]
struct LegacyCall {
    call_id: CallId,
    named: bool,
}

/// The tool calls of one stream.
#[derive(Clone, Debug)]
pub(super) struct ToolCalls {
    by_key: BTreeMap<u32, ToolState>,
    by_vendor_id: BTreeMap<String, u32>,
    index_optional: bool,
    legacy: Option<LegacyCall>,
}

impl ToolCalls {
    /// A tracker for a wire, honouring whether its chunks may omit the index.
    pub(super) fn new(index_optional: bool) -> Self {
        Self {
            by_key: BTreeMap::new(),
            by_vendor_id: BTreeMap::new(),
            index_optional,
            legacy: None,
        }
    }

    /// Reads one entry of a `tool_calls` array.
    ///
    /// `continuity_path` is where the vendor keeps opaque material of the call
    /// inside its own object, when it keeps any ([`Quirk::ToolCallContinuityField`]):
    /// the material is decoded from the call and merged into the fragment under
    /// that path, so a later turn replays it exactly where it came from.
    ///
    /// # Errors
    ///
    /// Returns a codec error when a continuity fragment cannot be built.
    pub(super) fn read(
        &mut self,
        continuity: &OpenAiContinuity,
        continuity_path: Option<&str>,
        call: &Value,
        events: &mut Vec<StreamEvent>,
    ) -> Result<()> {
        let vendor = opt_str(call, "id");
        let key = match call.get("index").and_then(Value::as_u64) {
            Some(index) => u32::try_from(index).unwrap_or(u32::MAX),
            None if self.index_optional => vendor
                .and_then(|id| self.by_vendor_id.get(id).copied())
                .unwrap_or_else(|| self.next_key()),
            None => 0,
        };
        if let Some(vendor) = vendor {
            self.by_vendor_id.entry(vendor.to_owned()).or_insert(key);
        }
        let index = TOOL_BASE.saturating_add(key);
        let function = call.get("function");
        let name = function
            .and_then(|function| function.get("name"))
            .and_then(Value::as_str);
        let arguments = function
            .and_then(|function| function.get("arguments"))
            .and_then(Value::as_str)
            .unwrap_or("");

        let call_id = if let Some(state) = self.by_key.get(&key) {
            state.call_id
        } else {
            let id = CallId::new();
            self.by_key.insert(
                key,
                ToolState {
                    call_id: id,
                    named: name.is_some(),
                },
            );
            events.push(StreamEvent::ToolCallStart {
                index,
                call_id: id,
                name: name.unwrap_or_default().to_owned(),
            });
            if let Some(vendor) = vendor {
                let mut wire = serde_json::json!({ "call_id": vendor });
                if let Some(path) = continuity_path {
                    if let Some(material) = camino(call, path) {
                        if let Value::Object(fields) = &mut wire {
                            for (key, value) in material {
                                fields.insert(key, value);
                            }
                        }
                    }
                }
                events.push(StreamEvent::Continuity {
                    index,
                    fragment: continuity.fragment(&wire)?,
                });
            }
            id
        };

        if let Some(name) = name.filter(|_| !self.named(key)) {
            if let Some(state) = self.by_key.get_mut(&key) {
                state.named = true;
            }
            events.push(StreamEvent::ToolCallDelta {
                index,
                call_id,
                name: Some(name.to_owned()),
                arguments: String::new(),
            });
        }
        if !arguments.is_empty() {
            events.push(StreamEvent::ToolCallDelta {
                index,
                call_id,
                name: None,
                arguments: arguments.to_owned(),
            });
        }
        Ok(())
    }

    /// Maps the deprecated `function_call` delta shape, which carries the name
    /// and arguments without an id or index, onto a tool call so it is never
    /// dropped.
    pub(super) fn read_legacy(&mut self, call: &Value, events: &mut Vec<StreamEvent>) {
        let name = opt_str(call, "name");
        let arguments = opt_str(call, "arguments").unwrap_or("");
        let call_id = if let Some(state) = &mut self.legacy {
            let call_id = state.call_id;
            if let Some(name) = name.filter(|_| !state.named) {
                state.named = true;
                events.push(StreamEvent::ToolCallDelta {
                    index: FUNCTION_CALL_INDEX,
                    call_id,
                    name: Some(name.to_owned()),
                    arguments: String::new(),
                });
            }
            call_id
        } else {
            let call_id = CallId::new();
            self.legacy = Some(LegacyCall {
                call_id,
                named: name.is_some(),
            });
            events.push(StreamEvent::ToolCallStart {
                index: FUNCTION_CALL_INDEX,
                call_id,
                name: name.unwrap_or_default().to_owned(),
            });
            call_id
        };
        if !arguments.is_empty() {
            events.push(StreamEvent::ToolCallDelta {
                index: FUNCTION_CALL_INDEX,
                call_id,
                name: None,
                arguments: arguments.to_owned(),
            });
        }
    }

    fn named(&self, key: u32) -> bool {
        self.by_key.get(&key).is_some_and(|state| state.named)
    }

    /// The next free key: one past the highest used, so two calls never share
    /// one.
    fn next_key(&self) -> u32 {
        self.by_key
            .keys()
            .next_back()
            .map_or(0, |last| last.saturating_add(1))
    }
}

/// The object a dotted `path` names inside `call`, if it is there.
///
/// `extra_content.google` reads `call["extra_content"]["google"]`; the last
/// segment's value is kept whole, since it is the vendor's material.
fn camino(call: &Value, path: &str) -> Option<serde_json::Map<String, Value>> {
    let mut segments = path.split('.');
    let first = segments.next()?;
    let mut cursor = call.get(first)?;
    for segment in segments {
        cursor = cursor.get(segment)?;
    }
    Some(serde_json::Map::from_iter([(
        first.to_owned(),
        cursor.clone(),
    )]))
}
