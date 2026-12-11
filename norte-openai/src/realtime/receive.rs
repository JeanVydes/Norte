//! Typed Realtime server variants. Unknown notifications retain their bounded original envelope.
use norte_core::{
    Result,
    realtime::{RealtimeEvent as Event, RealtimeFrame},
    wire::base64_decode,
};
use norte_http::duplex::session::framing::{
    HandshakeStage, received_tool_call_id, reported_tokens,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
#[derive(Deserialize)]
struct Header {
    event_id: Option<String>,
    response_id: Option<String>,
    item_id: Option<String>,
    output_index: Option<u64>,
    content_index: Option<u64>,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Correlation {
    Named { id: Option<String> },
    Other(serde::de::IgnoredAny),
}
#[derive(Deserialize)]
struct Related {
    response: Option<Correlation>,
}
#[derive(Deserialize)]
struct Envelope {
    #[serde(flatten)]
    header: Header,
    #[serde(flatten)]
    kind: Notification,
}
#[derive(Deserialize)]
#[serde(tag = "type")]
enum Notification {
    #[serde(rename = "response.output_text.delta")]
    Text { delta: String },
    #[serde(rename = "response.output_audio_transcript.delta")]
    Transcript { delta: String },
    #[serde(rename = "response.output_audio.delta")]
    Audio { delta: String },
    #[serde(rename = "input_audio_buffer.speech_started")]
    Speech,
    #[serde(rename = "response.done")]
    Done { response: Response },
    #[serde(rename = "response.output_item.done")]
    Item { item: Item },
    #[serde(rename = "error")]
    Error { error: Problem },
    #[serde(rename = "session.created")]
    Created { session: SessionHeader },
    #[serde(rename = "session.updated")]
    Updated { session: SessionHeader },
    #[serde(other)]
    Other,
}
#[derive(Deserialize)]
struct SessionHeader {
    id: String,
}
#[derive(Deserialize)]
struct Problem {
    code: Option<String>,
    message: String,
}
#[derive(Deserialize)]
struct Response {
    id: Option<String>,
    status: String,
    usage: Option<UsageReport>,
    status_details: Option<StatusDetail>,
}
#[derive(Serialize, Deserialize)]
struct StatusDetail {
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<StatusError>,
    #[serde(flatten)]
    native: BTreeMap<String, Value>,
}
#[derive(Serialize, Deserialize)]
struct StatusError {
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    #[serde(flatten)]
    native: BTreeMap<String, Value>,
}
#[derive(Serialize)]
struct DetailEvent {
    status_details: StatusDetail,
}
#[derive(Deserialize)]
struct UsageReport {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    #[serde(flatten)]
    vendor: BTreeMap<String, Value>,
}
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Item {
    FunctionCall {
        #[serde(flatten)]
        state: CallState,
    },
    #[serde(other)]
    Other,
}
#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum CallState {
    Completed {
        id: Option<String>,
        call_id: String,
        name: norte_core::ToolName,
        arguments: String,
    },
    #[serde(other)]
    Other,
}
pub(super) fn acknowledged(v: &str, stage: HandshakeStage) -> bool {
    matches!(
        (serde_json::from_str::<Notification>(v), stage),
        (Ok(Notification::Updated { .. }), HandshakeStage::Configured)
            | (
                Ok(Notification::Created { .. }),
                HandshakeStage::ServerHello
            )
    )
}
pub(super) fn openai(v: &str) -> Result<RealtimeFrame> {
    let Envelope { header: h, kind } = serde_json::from_str(v)?;
    let mut f = RealtimeFrame {
        event_id: h.event_id,
        response_id: h.response_id,
        item_id: h.item_id,
        output_index: h.output_index,
        content_index: h.content_index,
        events: Vec::new(),
    };
    let ev = match kind {
        Notification::Text { delta } => Event::Text(delta),
        Notification::Transcript { delta } => Event::Transcript(delta),
        Notification::Audio { delta } => Event::Audio {
            bytes: base64_decode("realtime", &delta)?,
            format: None,
        },
        Notification::Speech => Event::SpeechStarted,
        Notification::Error { error } => Event::ProviderError {
            code: error.code,
            message: error.message,
        },
        Notification::Done { response } => {
            f.response_id = f.response_id.or(response.id);
            if let Some(u) = response.usage {
                f.events
                    .push(reported_tokens(u.input_tokens, u.output_tokens, u.vendor));
            }
            if let Some(status_details) = response.status_details {
                f.events
                    .push(Event::Native(serde_json::to_value(DetailEvent {
                        status_details,
                    })?));
            }
            Event::ResponseEnded(Some(response.status))
        }
        Notification::Item {
            item:
                Item::FunctionCall {
                    state:
                        CallState::Completed {
                            id,
                            call_id,
                            name,
                            arguments,
                        },
                },
        } => {
            f.item_id = id.or(f.item_id);
            Event::ToolCall {
                call_id: received_tool_call_id(call_id)?,
                name,
                arguments: serde_json::from_str(&arguments)?,
            }
        }
        Notification::Created { session } | Notification::Updated { session } => {
            if session.id.is_empty() {
                return Err(norte_core::Error::Codec(
                    "empty realtime session identifier".into(),
                ));
            }
            Event::Native(serde_json::from_str(v)?)
        }
        Notification::Item { .. } | Notification::Other => {
            if f.response_id.is_none() {
                f.response_id = match serde_json::from_str::<Related>(v)?.response {
                    Some(Correlation::Named { id }) => id,
                    _ => None,
                };
            }
            Event::Native(serde_json::from_str(v)?)
        }
    };
    f.events.push(ev);
    Ok(f)
}
