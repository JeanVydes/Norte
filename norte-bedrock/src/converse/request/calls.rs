//! The vendor id of each tool call, recovered from its continuity token.
//!
//! A call's id on the wire is the vendor's (`tooluse_...`), not the neutral one
//! the core assigned, and the only place it survives is the opaque token the
//! stream attached to the call. An assistant turn and the results answering it
//! must spell the same id, so the index is built once per request and read by
//! both.

use std::collections::BTreeMap;

use norte_core::{CallId, Message, Part};

use crate::continuity::{BedrockContinuity, BedrockContinuityPayload};

/// The vendor id of each call, by the neutral id of the call.
pub(super) type CallIndex = BTreeMap<CallId, String>;

/// Reads every call in `messages` and keeps the vendor id its token carries.
///
/// A call without a token is absent from the index: it keeps its neutral id as
/// the vendor one, which is all a request built without a stream can know.
pub(super) fn call_index(continuity: &BedrockContinuity, messages: &[Message]) -> CallIndex {
    let mut index = CallIndex::new();
    for message in messages {
        for part in &message.parts {
            let Part::ToolCall(call) = part else {
                continue;
            };
            let Some(token) = &call.continuity else {
                continue;
            };
            let Ok(BedrockContinuityPayload::ToolUse { vendor_id }) = continuity.decode(token)
            else {
                continue;
            };
            index.insert(call.call_id, vendor_id);
        }
    }
    index
}

/// The id the vendor knows `id` by.
pub(super) fn vendor_call(calls: &CallIndex, id: CallId) -> String {
    calls.get(&id).cloned().unwrap_or_else(|| id.to_string())
}
