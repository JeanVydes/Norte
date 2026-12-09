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

use super::path::camino;

/// The part index tool calls start from, well clear of text and reasoning.
pub(super) const TOOL_BASE: u32 = 1000;
/// The part index of the deprecated `function_call` shape.
pub(super) const FUNCTION_CALL_INDEX: u32 = TOOL_BASE - 1;

/// What a call has said so far.
#[derive(Clone, Debug)]
struct ToolState {
    call_id: CallId,
    named: bool,
    /// The vendor id, once a chunk carried it: a call may open with only its
    /// name and learn its id later.
    vendor: Option<String>,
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
    /// What each call already reported in continuity, so a repeated chunk does
    /// not repeat the event and a late field is not lost.
    reported: BTreeMap<u32, serde_json::Map<String, Value>>,
}

impl ToolCalls {
    /// A tracker for a wire, honouring whether its chunks may omit the index.
    pub(super) fn new(index_optional: bool) -> Self {
        Self {
            by_key: BTreeMap::new(),
            by_vendor_id: BTreeMap::new(),
            index_optional,
            legacy: None,
            reported: BTreeMap::new(),
        }
    }

    /// Reads one entry of a `tool_calls` array.
    ///
    /// `continuity_path` is where the vendor keeps opaque material of the call
    /// inside its own object, when it keeps any
    /// ([`Quirk::ToolCallContinuityField`](norte_http::Quirk::ToolCallContinuityField)):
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
        let vendor = norte_core::wire::opt_str(call, "id");
        let key = match call.get("index").and_then(Value::as_u64) {
            Some(index) => u32::try_from(index).unwrap_or(u32::MAX),
            None if self.index_optional => self.correlate(vendor)?,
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
                    vendor: vendor.map(ToOwned::to_owned),
                },
            );
            events.push(StreamEvent::ToolCallStart {
                index,
                call_id: id,
                name: name.unwrap_or_default().to_owned(),
            });
            id
        };

        // The vendor id and its opaque material may arrive on any chunk, not
        // only the first: the fragment is emitted whenever the call carries
        // something new, and once per call when it carries nothing new.
        let mut wire = serde_json::Map::new();
        if let Some(vendor) = vendor {
            wire.insert("call_id".to_owned(), Value::String(vendor.to_owned()));
        }
        if let Some(path) = continuity_path {
            if let Some((key_name, value)) = camino(call, path) {
                wire.insert(key_name, value);
            }
        }
        if !wire.is_empty() && self.record(key, &wire) {
            events.push(StreamEvent::Continuity {
                index,
                fragment: continuity.fragment(&Value::Object(wire))?,
            });
        }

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
        let name = norte_core::wire::opt_str(call, "name");
        let arguments = norte_core::wire::opt_str(call, "arguments").unwrap_or("");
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

    /// The key a chunk with no index belongs to.
    ///
    /// In order:
    ///
    /// - the id is already known: that call, whatever else is in flight;
    /// - the id is new and exactly one call is in flight without an id yet: it is
    ///   the id of that call, which was opened anonymously;
    /// - the id is new and no call is in flight: the first call;
    /// - the id is absent and exactly one call is in flight: that one, because a
    ///   vendor that stops repeating the id is still talking about it;
    /// - the id is new and every call in flight already has one: a second call,
    ///   with a key of its own.
    ///
    /// Anything else is ambiguous: no id, several calls in flight.
    ///
    /// # Errors
    ///
    /// Returns a codec error when the chunk names no call and more than one is
    /// in flight.
    fn correlate(&mut self, vendor: Option<&str>) -> Result<u32> {
        if let Some(key) = vendor.and_then(|id| self.by_vendor_id.get(id).copied()) {
            return Ok(key);
        }
        if self.by_key.is_empty() {
            return Ok(0);
        }
        match (vendor, self.by_key.len()) {
            (None, 1) => Ok(self.by_key.keys().next().copied().unwrap_or(0)),
            (None, _) => Err(norte_core::Error::Codec(
                "openai chat: a tool call chunk carries neither index nor id, and more than \
                 one call is in flight"
                    .to_owned(),
            )),
            (Some(id), _) => {
                // The one call without an id is this id's call: it was opened
                // anonymously because the vendor sent the name first.
                let anonymous: Vec<u32> = self
                    .by_key
                    .iter()
                    .filter(|(key, state)| {
                        state.vendor.is_none()
                            && !self.by_vendor_id.values().any(|known| known == *key)
                    })
                    .map(|(key, _)| *key)
                    .collect();
                if let [key] = anonymous.as_slice() {
                    self.by_vendor_id.insert(id.to_owned(), *key);
                    if let Some(state) = self.by_key.get_mut(key) {
                        state.vendor = Some(id.to_owned());
                    }
                    return Ok(*key);
                }
                // Otherwise a new id is a new call: one past the highest key.
                Ok(self
                    .by_key
                    .keys()
                    .next_back()
                    .map_or(0, |last| last.saturating_add(1)))
            }
        }
    }

    fn named(&self, key: u32) -> bool {
        self.by_key.get(&key).is_some_and(|state| state.named)
    }

    /// Records what a call's fragment now holds, and says whether it is new.
    ///
    /// A repeated vendor id on every chunk must not repeat the continuity
    /// event: only a field the call had not sent yet makes it worth emitting.
    fn record(&mut self, key: u32, wire: &serde_json::Map<String, Value>) -> bool {
        let held = self.reported.entry(key).or_default();
        let mut changed = false;
        for (field, value) in wire {
            if held.get(field) != Some(value) {
                held.insert(field.clone(), value.clone());
                changed = true;
            }
        }
        changed
    }
}
