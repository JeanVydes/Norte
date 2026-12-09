//! Known Live server messages. Native parts, tool arguments and vendor metadata stay lossless.
use norte_core::{
    Error, ModelRef, Result,
    realtime::{RealtimeEvent as Event, RealtimeFrame, ResumeHandle},
    wire::base64_decode,
};
use norte_http::duplex::session::framing::reported_tokens;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Frame {
    setup_complete: Option<Marker>,
    server_content: Option<Content>,
    tool_call: Option<Calls>,
    session_resumption_update: Option<Resume>,
    go_away: Option<Marker>,
    usage_metadata: Option<Tokens>,
    #[serde(flatten)]
    extensions: BTreeMap<String, Value>,
}
#[derive(Deserialize)]
struct Marker {
    #[serde(flatten)]
    _native: BTreeMap<String, serde::de::IgnoredAny>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Content {
    model_turn: Option<Turn>,
    output_transcription: Option<Transcript>,
    #[serde(default)]
    interrupted: bool,
    #[serde(default)]
    turn_complete: bool,
    #[serde(flatten)]
    extensions: BTreeMap<String, Value>,
}
#[derive(Deserialize)]
struct Turn {
    #[serde(flatten)]
    extensions: BTreeMap<String, serde::de::IgnoredAny>,
    parts: Vec<Part>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Part {
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thought: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    inline_data: Option<Blob>,
    #[serde(flatten)]
    extensions: BTreeMap<String, Value>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Blob {
    mime_type: String,
    data: String,
    #[serde(flatten)]
    extensions: BTreeMap<String, Value>,
}
#[derive(Deserialize)]
struct Transcript {
    #[serde(flatten)]
    extensions: BTreeMap<String, serde::de::IgnoredAny>,
    text: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Calls {
    #[serde(flatten)]
    extensions: BTreeMap<String, serde::de::IgnoredAny>,
    function_calls: Vec<Call>,
}
#[derive(Deserialize)]
struct Call {
    #[serde(flatten)]
    extensions: BTreeMap<String, serde::de::IgnoredAny>,
    id: String,
    name: norte_core::ToolName,
    #[serde(default)]
    args: serde_json::Map<String, Value>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Resume {
    #[serde(flatten)]
    extensions: BTreeMap<String, serde::de::IgnoredAny>,
    resumable: bool,
    new_handle: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Tokens {
    prompt_token_count: Option<u64>,
    response_token_count: Option<u64>,
    #[serde(flatten)]
    vendor: BTreeMap<String, Value>,
}
pub(super) fn acknowledged(v: &str) -> bool {
    serde_json::from_str::<Frame>(v).is_ok_and(|f| f.setup_complete.is_some())
}
pub(super) fn gemini(v: &str, model: &ModelRef, scope: Option<&str>) -> Result<RealtimeFrame> {
    let frame: Frame = serde_json::from_str(v)?;
    let mut out = Vec::new();
    let mut native = !frame.extensions.is_empty() || frame.setup_complete.is_some();
    if let Some(content) = frame.server_content {
        native |= !content.extensions.is_empty();
        if let Some(turn) = content.model_turn {
            native |= !turn.extensions.is_empty();
            parts(turn.parts, &mut out)?;
        }
        if let Some(t) = content.output_transcription {
            native |= !t.extensions.is_empty();
            out.push(Event::Transcript(t.text));
        }
        if content.interrupted {
            out.push(Event::Interrupted);
        }
        if content.turn_complete {
            out.push(Event::ResponseEnded(None));
        }
    }
    if let Some(c) = frame.tool_call {
        native |=
            !c.extensions.is_empty() || c.function_calls.iter().any(|f| !f.extensions.is_empty());
        if c.function_calls.len() > 128 {
            return Err(Error::LimitExceeded {
                what: "Live calls per frame".into(),
                limit: 128,
            });
        }
        out.extend(c.function_calls.into_iter().map(|c| Event::ToolCall {
            call_id: c.id,
            name: c.name,
            arguments: Value::Object(c.args),
        }));
    }
    if let Some(r) = frame.session_resumption_update {
        native |= !r.extensions.is_empty();
        let handle = if r.resumable {
            Some(ResumeHandle::new(
                model.clone(),
                scope.map(str::to_owned),
                r.new_handle
                    .ok_or_else(|| Error::Codec("resumable Live update omitted handle".into()))?,
            )?)
        } else {
            None
        };
        out.push(Event::Resume(handle));
    }
    if frame.go_away.is_some() {
        out.push(Event::GoAway);
        native = true;
    }
    if let Some(u) = frame.usage_metadata {
        out.push(reported_tokens(
            u.prompt_token_count,
            u.response_token_count,
            u.vendor,
        ));
    }
    if native || out.is_empty() {
        out.push(Event::Native(serde_json::from_str(v)?));
    }
    Ok(RealtimeFrame {
        events: out,
        ..Default::default()
    })
}
fn parts(parts: Vec<Part>, out: &mut Vec<Event>) -> Result<()> {
    if parts.len() > 256 {
        return Err(Error::LimitExceeded {
            what: "Live parts per frame".into(),
            limit: 256,
        });
    }
    for p in parts {
        if p.thought == Some(true) {
            out.push(Event::Native(serde_json::to_value(p)?));
            continue;
        }
        // Mixed/extended parts remain available as native annotations alongside useful output.
        let vendor = !p.extensions.is_empty()
            || p.inline_data
                .as_ref()
                .is_some_and(|b| !b.extensions.is_empty());
        if vendor {
            out.push(Event::Native(serde_json::to_value(&p)?));
        }
        if let Some(t) = p.text {
            out.push(Event::Text(t));
        } else if let Some(b) = p
            .inline_data
            .as_ref()
            .filter(|b| b.mime_type.starts_with("audio/"))
        {
            out.push(Event::Audio(base64_decode("Live", &b.data)?));
        } else if !vendor {
            out.push(Event::Native(serde_json::to_value(p)?));
        }
    }
    Ok(())
}
