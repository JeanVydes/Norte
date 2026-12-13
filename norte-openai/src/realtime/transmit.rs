//! Client Realtime frames. Tool schemas and results belong to the application.
use norte_core::{
    ModelRef, Result,
    realtime::{RealtimeCommand as Cmd, RealtimeConfig, Resumption, TurnDetection},
    wire::base64_encode,
};
use norte_http::duplex::session::framing::{bound, declarations, unsupported, validate};
use serde::Serialize;
use serde_json::Value;
#[derive(Serialize)]
#[serde(tag = "type")]
enum Envelope<'a> {
    #[serde(rename = "session.update")]
    Update { session: Session<'a> },
    #[serde(rename = "conversation.item.create")]
    Item { item: Item },
    #[serde(rename = "input_audio_buffer.append")]
    Append { audio: String },
    #[serde(rename = "input_audio_buffer.commit")]
    Commit,
    #[serde(rename = "response.create")]
    Respond,
    #[serde(rename = "response.cancel")]
    Cancel,
}
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Item {
    Message { role: Role, content: [Content; 1] },
    FunctionCallOutput { call_id: String, output: String },
}
#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum Role {
    User,
}
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Content {
    InputText { text: String },
}
#[derive(Serialize)]
#[serde(tag = "type", rename = "realtime")]
struct Session<'a> {
    output_modalities: [&'static str; 1],
    tools: Vec<Tool<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    instructions: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    audio: Option<Audio<'a>>,
}
#[derive(Serialize)]
#[serde(tag = "type", rename = "function")]
struct Tool<'a> {
    name: &'a str,
    description: &'a str,
    parameters: &'a Value,
}
#[derive(Serialize)]
struct Audio<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    output: Option<Voice<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    input: Option<Manual>,
}
#[derive(Serialize)]
struct Voice<'a> {
    voice: &'a str,
}
#[derive(Serialize)]
struct Manual {
    turn_detection: (),
}
pub(super) fn setup(model: &ModelRef, c: &RealtimeConfig, max: usize) -> Result<String> {
    if !matches!(c.resume, Resumption::Disabled) {
        return Err(unsupported(model, "OpenAI Realtime session resumption"));
    }
    let tools = declarations(model, c, max, |t| Tool {
        name: t.name.as_str(),
        description: &t.description,
        parameters: &t.parameters,
    })?;
    let voice = c.voice.as_deref().map(|voice| Voice { voice });
    let manual = (c.detection == TurnDetection::Manual).then_some(Manual { turn_detection: () });
    let audio = (voice.is_some() || manual.is_some()).then_some(Audio {
        output: voice,
        input: manual,
    });
    bound(
        &Envelope::Update {
            session: Session {
                output_modalities: [match c.output {
                    norte_core::realtime::LiveOutput::Text => "text",
                    norte_core::realtime::LiveOutput::Audio => "audio",
                }],
                tools,
                instructions: c.instructions.as_deref(),
                audio,
            },
        },
        max,
    )
}
pub(super) fn command(model: &ModelRef, cmd: Cmd, max: usize) -> Result<String> {
    validate(&cmd, max)?;
    let frame = match cmd {
        Cmd::Text(text) => Envelope::Item {
            item: Item::Message {
                role: Role::User,
                content: [Content::InputText { text }],
            },
        },
        Cmd::Audio { pcm, rate } if rate.get() == 24000 => Envelope::Append {
            audio: base64_encode(&pcm),
        },
        Cmd::Audio { .. } => return Err(unsupported(model, "PCM16 rate other than 24 kHz")),
        Cmd::CommitAudio => Envelope::Commit,
        Cmd::Respond => Envelope::Respond,
        Cmd::CancelResponse => Envelope::Cancel,
        Cmd::ToolResult {
            call_id, result, ..
        } => Envelope::Item {
            item: Item::FunctionCallOutput {
                call_id,
                output: bound(&result, max)?,
            },
        },
        _ => {
            return Err(unsupported(
                model,
                "this realtime command or turn-detection mode",
            ));
        }
    };
    bound(&frame, max)
}
