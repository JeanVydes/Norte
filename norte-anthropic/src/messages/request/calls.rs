//! The call index: a neutral call id mapped to the vendor's tool-use id.

use std::collections::BTreeMap;

use crate::continuity::AnthropicContinuity;
use crate::json::opt_str;

use super::{CallId, Message, Part};

pub(super) type CallIndex = BTreeMap<CallId, String>;

pub(super) fn call_index(continuity: &AnthropicContinuity, messages: &[Message]) -> CallIndex {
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
            let Some(vendor) = opt_str(&value, "tool_use_id") else {
                continue;
            };
            index.insert(call.call_id, vendor.to_owned());
        }
    }
    index
}

pub(super) fn vendor_call(calls: &CallIndex, id: CallId) -> String {
    calls.get(&id).map_or_else(|| id.to_string(), Clone::clone)
}
