//! Known Live server messages. Native parts, tool arguments and vendor metadata stay lossless.
use norte_core::{
    Error, MimeType, ModelRef, Result,
    realtime::{DetailedRealtimeFrame, RealtimeAudioFormat, RealtimeEvent as Event, ResumeHandle},
    wire::base64_decode,
};
use norte_http::duplex::session::framing::{received_tool_call_id, reported_tokens};
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{IgnoredAny, MapAccess, Visitor},
};
use serde_json::Value;
use std::{collections::BTreeMap, num::NonZeroU32};
/// These fields only decide whether to emit the original bounded frame. Consume
/// unknown members without copying their keys and values into a second tree.
fn has_extensions<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<bool, D::Error> {
    struct Seen;
    impl<'de> Visitor<'de> for Seen {
        type Value = bool;

        fn expecting(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            out.write_str("a Live protocol object")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<bool, A::Error> {
            let mut seen = false;
            while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {
                seen = true;
            }
            Ok(seen)
        }
    }
    deserializer.deserialize_map(Seen)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Frame {
    setup_complete: Option<Marker>,
    server_content: Option<Content>,
    tool_call: Option<Calls>,
    session_resumption_update: Option<Resume>,
    go_away: Option<Marker>,
    usage_metadata: Option<Tokens>,
    #[serde(flatten, deserialize_with = "has_extensions")]
    has_extensions: bool,
}
#[derive(Deserialize)]
struct Marker {
    #[serde(flatten, deserialize_with = "has_extensions")]
    _has_extensions: bool,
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
    #[serde(flatten, deserialize_with = "has_extensions")]
    has_extensions: bool,
}
#[derive(Deserialize)]
struct Turn {
    #[serde(flatten, deserialize_with = "has_extensions")]
    has_extensions: bool,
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
    #[serde(flatten, deserialize_with = "has_extensions")]
    has_extensions: bool,
    text: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Calls {
    #[serde(flatten, deserialize_with = "has_extensions")]
    has_extensions: bool,
    function_calls: Vec<Call>,
}
#[derive(Deserialize)]
struct Call {
    #[serde(flatten, deserialize_with = "has_extensions")]
    has_extensions: bool,
    id: String,
    name: norte_core::ToolName,
    #[serde(default)]
    args: serde_json::Map<String, Value>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Resume {
    #[serde(flatten, deserialize_with = "has_extensions")]
    has_extensions: bool,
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
pub(super) fn gemini(
    v: &str,
    model: &ModelRef,
    scope: Option<&str>,
) -> Result<DetailedRealtimeFrame> {
    let frame: Frame = serde_json::from_str(v)?;
    let mut out = DetailedRealtimeFrame::default();
    let mut native = frame.has_extensions || frame.setup_complete.is_some();
    if let Some(content) = frame.server_content {
        native |= content.has_extensions;
        if let Some(turn) = content.model_turn {
            native |= turn.has_extensions;
            parts(turn.parts, &mut out)?;
        }
        if let Some(t) = content.output_transcription {
            native |= t.has_extensions;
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
        native |= c.has_extensions || c.function_calls.iter().any(|f| f.has_extensions);
        if c.function_calls.len() > 128 {
            return Err(Error::LimitExceeded {
                what: "Live calls per frame".into(),
                limit: 128,
            });
        }
        for call in c.function_calls {
            out.push(Event::ToolCall {
                call_id: received_tool_call_id(call.id)?,
                name: call.name,
                arguments: Value::Object(call.args),
            });
        }
    }
    if let Some(r) = frame.session_resumption_update {
        native |= r.has_extensions;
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
    if native || out.frame().events.is_empty() {
        out.push(Event::Native(serde_json::from_str(v)?));
    }
    Ok(out)
}
fn parts(parts: Vec<Part>, out: &mut DetailedRealtimeFrame) -> Result<()> {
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
        } else if let Some(b) = p.inline_data.as_ref().filter(|b| {
            b.mime_type
                .split_once('/')
                .is_some_and(|(kind, _)| kind.trim_start().eq_ignore_ascii_case("audio"))
        }) {
            let audio = base64_decode("Live", &b.data)?;
            if let Some(format) = audio_format(&b.mime_type) {
                out.push_audio(audio, format);
            } else {
                out.push(Event::Audio(audio));
            }
        } else if !vendor {
            out.push(Event::Native(serde_json::to_value(p)?));
        }
    }
    Ok(())
}

// Only PCM's explicit rate is meaningful here. Other media types and
// ambiguous parameters still deliver the bytes with no invented sample rate.
fn audio_format(content_type: &str) -> Option<RealtimeAudioFormat> {
    let (essence, parameters) = content_type.split_once(';').unwrap_or((content_type, ""));
    let mime = MimeType::new(essence.trim()).ok()?;
    let rate = if mime.as_str().eq_ignore_ascii_case("audio/pcm") {
        pcm_rate(parameters)
    } else {
        None
    };
    RealtimeAudioFormat::new(mime, rate)
}

// Gemini's PCM declaration uses unquoted decimal Hz; leave quoted parameter
// syntax unparsed rather than mistaking a semicolon inside a value for a rate.
fn pcm_rate(parameters: &str) -> Option<NonZeroU32> {
    if parameters.contains('"') {
        return None;
    }
    let mut rate = None;
    for parameter in parameters.split(';') {
        let (name, value) = parameter.split_once('=')?;
        if name.trim().eq_ignore_ascii_case("rate") {
            let value = value.trim();
            if rate.is_some() || !value.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            rate = Some(value.parse().ok()?);
        }
    }
    rate
}
