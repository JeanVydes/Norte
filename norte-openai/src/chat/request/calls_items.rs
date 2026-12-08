//! The tool calls and the audio reference of an assistant turn, written back as
//! the wire sent them.
//!
//! A call keeps the vendor's id (from its continuity) and the opaque material
//! the vendor nested under a path of its own, and an audio turn is replayed by
//! the id of the response that produced it.

use norte_core::{Message, Part};
use norte_http::{Quirk, Quirks};
use serde_json::Value;

use super::super::AUDIO_ID_KEY;
use super::super::types::{CalledFunction, ToolCallItem, ToolCallKind};
use super::calls::{CallIndex, material, nested, vendor_call};

pub(super) fn assistant_audio_id(message: &Message) -> Option<&str> {
    message.parts.iter().find_map(|part| match part {
        Part::Media(media) => media
            .metadata
            .extension
            .get(AUDIO_ID_KEY)
            .and_then(Value::as_str),
        _ => None,
    })
}

pub(super) fn assistant_tool_calls(
    calls: &CallIndex,
    message: &Message,
    quirks: &Quirks,
) -> Vec<ToolCallItem> {
    // Where the vendor keeps opaque material of a call, when it keeps any.
    let path = quirks.iter().find_map(|quirk| match quirk {
        Quirk::ToolCallContinuityField { path } => Some(path.as_str()),
        _ => None,
    });
    message
        .parts
        .iter()
        .filter_map(Part::as_tool_call)
        .map(|call| {
            let mut item = ToolCallItem {
                id: vendor_call(calls, call.call_id),
                kind: ToolCallKind::Function,
                function: CalledFunction {
                    name: call.name.to_string(),
                    arguments: super::tools::arguments(quirks, &call.arguments),
                },
                extra: None,
            };
            if let Some(path) = path {
                if let Some(value) = material(calls, call.call_id, path) {
                    item.extra = nested(path, value);
                }
            }
            item
        })
        .collect()
}
