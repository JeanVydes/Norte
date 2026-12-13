//! Gemini Live commands and setup; schemas and function results are application-defined.
use norte_core::{
    ModelRef, Result,
    realtime::{LiveOutput, RealtimeCommand as Cmd, RealtimeConfig, Resumption, TurnDetection},
    wire::base64_encode,
};
use norte_http::duplex::session::framing::{bound, declarations, unsupported, validate};
use serde::Serialize;
use serde_json::Value;
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
enum Frame<'a> {
    Setup(Setup<'a>),
    RealtimeInput(Input),
    ToolResponse(Responses),
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
enum Input {
    Text(String),
    Audio(Blob),
    ActivityStart(Empty),
    ActivityEnd(Empty),
}
#[derive(Serialize)]
struct Empty {}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Blob {
    mime_type: String,
    data: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Responses {
    function_responses: [ToolReply; 1],
}
#[derive(Serialize)]
struct ToolReply {
    id: String,
    name: String,
    response: serde_json::Map<String, Value>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Setup<'a> {
    model: String,
    generation_config: Generation<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<[Tools<'a>; 1]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    system_instruction: Option<Instruction<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    session_resumption: Option<Resume<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    realtime_input_config: Option<Activity>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Generation<'a> {
    response_modalities: [&'static str; 1],
    #[serde(skip_serializing_if = "Option::is_none")]
    speech_config: Option<Speech<'a>>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Speech<'a> {
    voice_config: Voice<'a>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Voice<'a> {
    prebuilt_voice_config: VoiceName<'a>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct VoiceName<'a> {
    voice_name: &'a str,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
enum Activity {
    AutomaticActivityDetection { disabled: bool },
}
#[derive(Serialize)]
struct Resume<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    handle: Option<&'a str>,
}
#[derive(Serialize)]
struct Instruction<'a> {
    parts: [Text<'a>; 1],
}
#[derive(Serialize)]
struct Text<'a> {
    text: &'a str,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Tools<'a> {
    function_declarations: Vec<Declaration<'a>>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Declaration<'a> {
    name: &'a str,
    description: &'a str,
    parameters_json_schema: &'a Value,
}
pub(super) fn setup(model: &ModelRef, c: &RealtimeConfig, max: usize) -> Result<String> {
    let ds = declarations(model, c, max, |t| Declaration {
        name: t.name.as_str(),
        description: &t.description,
        parameters_json_schema: &t.parameters,
    })?;
    let r = match &c.resume {
        Resumption::Disabled => None,
        Resumption::Enable => Some(Resume { handle: None }),
        Resumption::Handle(h) => Some(Resume {
            handle: Some(h.for_owner(model, c.scope.as_deref())?),
        }),
    };
    let generation = Generation {
        response_modalities: [match c.output {
            LiveOutput::Text => "TEXT",
            LiveOutput::Audio => "AUDIO",
        }],
        speech_config: c.voice.as_deref().map(|v| Speech {
            voice_config: Voice {
                prebuilt_voice_config: VoiceName { voice_name: v },
            },
        }),
    };
    let input = model.model.as_str();
    let m = input.strip_prefix("models/").unwrap_or(input);
    bound(
        &Frame::Setup(Setup {
            model: format!("models/{m}"),
            generation_config: generation,
            tools: (!ds.is_empty()).then_some([Tools {
                function_declarations: ds,
            }]),
            system_instruction: c.instructions.as_deref().map(|text| Instruction {
                parts: [Text { text }],
            }),
            session_resumption: r,
            realtime_input_config: (c.detection == TurnDetection::Manual)
                .then_some(Activity::AutomaticActivityDetection { disabled: true }),
        }),
        max,
    )
}
pub(super) fn command(
    model: &ModelRef,
    detection: TurnDetection,
    cmd: Cmd,
    max: usize,
) -> Result<String> {
    validate(&cmd, max)?;
    let frame = match cmd {
        Cmd::Text(t) => Frame::RealtimeInput(Input::Text(t)),
        Cmd::Audio { pcm, rate } => Frame::RealtimeInput(Input::Audio(Blob {
            mime_type: format!("audio/pcm;rate={}", rate.get()),
            data: base64_encode(&pcm),
        })),
        Cmd::ActivityStart if detection == TurnDetection::Manual => {
            Frame::RealtimeInput(Input::ActivityStart(Empty {}))
        }
        Cmd::ActivityEnd if detection == TurnDetection::Manual => {
            Frame::RealtimeInput(Input::ActivityEnd(Empty {}))
        }
        Cmd::ToolResult {
            call_id,
            name,
            result: Value::Object(response),
        } => Frame::ToolResponse(Responses {
            function_responses: [ToolReply {
                id: call_id,
                name: name.to_string(),
                response,
            }],
        }),
        _ => {
            return Err(unsupported(
                model,
                "this realtime command or turn-detection mode",
            ));
        }
    };
    bound(&frame, max)
}
