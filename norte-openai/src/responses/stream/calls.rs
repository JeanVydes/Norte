//! Track a Responses function call until its terminal item supplies native identity.

use std::collections::BTreeMap;

use norte_core::{
    CallId, Error, Result, StreamEvent,
    wire::{opt_str, str_field},
};
use serde_json::Value;

use crate::continuity::OpenAiContinuity;

#[derive(Clone, Debug, Default)]
pub(super) struct Calls {
    pending: BTreeMap<u32, Call>,
    seen: bool,
}

#[derive(Clone, Debug, Default)]
struct Call {
    id: CallId,
    name_seen: bool,
    arguments_seen: bool,
}

impl Calls {
    pub(super) fn seen(&self) -> bool {
        self.seen
    }

    pub(super) fn start(&mut self, index: u32, item: &Value) -> Result<Vec<StreamEvent>> {
        let name = str_field("openai", item, "name")?.to_owned();
        let call = self.pending.entry(index).or_default();
        self.seen = true;
        if std::mem::replace(&mut call.name_seen, true) {
            return Err(Error::Codec("duplicate Responses tool call start".into()));
        }
        Ok(vec![if call.arguments_seen {
            StreamEvent::ToolCallDelta {
                index,
                call_id: call.id,
                name: Some(name),
                arguments: String::new(),
            }
        } else {
            StreamEvent::ToolCallStart {
                index,
                call_id: call.id,
                name,
            }
        }])
    }

    pub(super) fn arguments(&mut self, index: u32, arguments: String) -> StreamEvent {
        let call = self.pending.entry(index).or_default();
        call.arguments_seen |= !arguments.is_empty();
        self.seen = true;
        StreamEvent::ToolCallDelta {
            index,
            call_id: call.id,
            name: None,
            arguments,
        }
    }

    pub(super) fn finish(
        &mut self,
        index: u32,
        item: &Value,
        continuity: &OpenAiContinuity,
    ) -> Result<Vec<StreamEvent>> {
        self.seen = true;
        let call = self.pending.remove(&index).unwrap_or_default();
        let mut events = Vec::new();
        if !call.name_seen || !call.arguments_seen {
            let name = if call.name_seen {
                None
            } else {
                Some(str_field("openai", item, "name")?.to_owned())
            };
            let arguments = if call.arguments_seen {
                String::new()
            } else {
                opt_str(item, "arguments").unwrap_or_default().to_owned()
            };
            events.push(StreamEvent::ToolCallDelta {
                index,
                call_id: call.id,
                name,
                arguments,
            });
        }
        let meta = serde_json::json!({
            "call_id": str_field("openai", item, "call_id")?,
            "id": opt_str(item, "id"),
        });
        events.push(StreamEvent::Continuity {
            index,
            fragment: continuity.fragment(&meta)?,
        });
        events.push(StreamEvent::ToolCallDone { index });
        Ok(events)
    }
}
