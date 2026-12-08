//! The vendor id of each tool call, and the opaque material it carries,
//! recovered from its continuity token.
//!
//! A call's id on the wire is the vendor's, not the neutral one the core
//! assigned, and the only place it survives is the opaque token the stream
//! attached to the call. An assistant turn and the results that answer it both
//! have to spell the same id, so the index is built once per request and read
//! by both. A token may also hold vendor material under a path of its own (a
//! thought signature inside `extra_content.google`), which is replayed exactly
//! where the vendor put it.

use std::collections::BTreeMap;

use norte_core::{CallId, Message, Part};
use serde_json::Value;

use crate::continuity::OpenAiContinuity;
use crate::json::opt_str;

/// The decoded continuity token of each call, by the neutral id of the call.
pub(super) type CallIndex = BTreeMap<CallId, Value>;

/// Reads every call in `messages` and keeps the token it carries.
///
/// A call without a token is absent from the index: it keeps its neutral id as
/// the vendor one, and there is no opaque material to replay.
pub(super) fn call_index(continuity: &OpenAiContinuity, messages: &[Message]) -> CallIndex {
    let mut index = CallIndex::new();
    for message in messages {
        for part in &message.parts {
            let Part::ToolCall(call) = part else {
                continue;
            };
            let Some(token) = &call.continuity else {
                continue;
            };
            let Ok(value) = continuity.decode(token) else {
                continue;
            };
            index.insert(call.call_id, value);
        }
    }
    index
}

/// The id the vendor knows `id` by.
pub(super) fn vendor_call(calls: &CallIndex, id: CallId) -> String {
    calls
        .get(&id)
        .and_then(|token| opt_str(token, "call_id"))
        .map_or_else(|| id.to_string(), ToOwned::to_owned)
}

/// The opaque material the token of `id` holds at `path`, when it holds any.
///
/// `path` is dotted, such as `extra_content.google`: the token keeps the
/// vendor's own nesting, so the first segment is the key and the rest is read
/// inside it.
pub(super) fn material(calls: &CallIndex, id: CallId, path: &str) -> Option<Value> {
    let mut cursor = calls.get(&id)?;
    let mut segments = path.split('.').peekable();
    while let Some(segment) = segments.next() {
        let next = cursor.get(segment)?;
        if segments.peek().is_none() {
            return Some(next.clone());
        }
        cursor = next;
    }
    None
}

/// The object `path` names, with `value` at its leaf: `extra_content.google`
/// and a signature gives `{"extra_content": {"google": <value>}}`.
///
/// The segments are built from the inside out, so the result nests exactly as
/// the path reads.
pub(super) fn nested(path: &str, value: Value) -> Option<(String, Value)> {
    let mut segments = path.split('.').collect::<Vec<_>>();
    let key = segments.first()?.to_string();
    let mut value = value;
    for segment in segments.drain(1..).rev() {
        let mut object = serde_json::Map::new();
        object.insert(segment.to_owned(), value);
        value = Value::Object(object);
    }
    Some((key, value))
}
