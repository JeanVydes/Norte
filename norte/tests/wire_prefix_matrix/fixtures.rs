//! Deterministic adapter fixtures for all 5 maintained conversational wires.

use std::error::Error;

use norte::anthropic::{AnthropicMessages, WIRE_MESSAGES};
use norte::bedrock::{BedrockConverse, presets as bedrock_presets};
use norte::gemini::{GeminiGenerate, WIRE_GENERATE};
use norte::http::{
    AuthScheme, AwsCredentials, AwsSigV4, AwsSigningConfig, Endpoint, GenerationWire, Quirks,
    ServiceBinding, VendorProfile,
};
use norte::openai::{OpenAiChat, OpenAiResponses, WIRE_CHAT, WIRE_RESPONSES};
use norte::{
    CacheKey, CallId, GenerationCapabilities, Message, Modality, ModelId, ModelRef, ModelRequest,
    Part, ProviderId, Role, TextPart, ToolCallPart, ToolKind, ToolName, ToolResultPart, ToolSpec,
    WireFamily,
};
use serde_json::{Value, json};

pub type Res<T> = Result<T, Box<dyn Error>>;

pub fn caps() -> Res<GenerationCapabilities> {
    Ok(GenerationCapabilities::builder()
        .input(Modality::Text)
        .output(Modality::Text)
        .tool_kind(ToolKind::Function)
        .build()?)
}

pub fn tool_spec(name: &str) -> Res<ToolSpec> {
    Ok(ToolSpec {
        name: ToolName::new(name)?,
        description: format!("Tool {name}"),
        kind: ToolKind::Function,
        parameters: json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}),
        declaration: None,
    })
}

pub fn fixture_messages(call_id: CallId) -> Res<Vec<Message>> {
    Ok(vec![
        Message::system("You are a deterministic engineering runtime."),
        Message::developer("Preserve exact tool schemas and prefixes."),
        Message::user("Read Cargo.toml"),
        Message::new(
            Role::Assistant,
            vec![
                Part::Text(TextPart::new("Reading file.")),
                Part::ToolCall(ToolCallPart {
                    call_id,
                    name: ToolName::new("read_file")?,
                    arguments: json!({"path":"Cargo.toml"}),
                    continuity: None,
                }),
            ],
        ),
        Message::tool(vec![ToolResultPart::text(call_id, "[workspace]\n")]),
        Message::assistant("Read complete."),
    ])
}

pub fn make_request(
    model: ModelRef,
    messages: Vec<Message>,
    boundaries: Vec<u32>,
) -> Res<ModelRequest> {
    let key = CacheKey::new("north:conv:00000000-0000-0000-0000-000000000001")?;
    let mut req = ModelRequest::new(model, messages).with_cache_key(key);
    req.tools = vec![tool_spec("edit_file")?, tool_spec("read_file")?];
    req.cache_boundaries = boundaries;
    Ok(req)
}

pub fn openai_chat() -> Res<OpenAiChat> {
    let profile = VendorProfile::builder()
        .provider(ProviderId::new("openai")?)
        .wire(WireFamily::new(WIRE_CHAT)?)
        .base_url("https://api.example.invalid/v1")
        .endpoint(Endpoint::Inference, "chat/completions")
        .auth(AuthScheme::bearer("sk-test"))
        .build()?;
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_model(ModelId::new("gpt-test")?)?;
    Ok(OpenAiChat::new(binding, caps()?)?)
}

pub fn openai_responses() -> Res<OpenAiResponses> {
    let profile = VendorProfile::builder()
        .provider(ProviderId::new("openai")?)
        .wire(WireFamily::new(WIRE_RESPONSES)?)
        .base_url("https://api.example.invalid/v1")
        .endpoint(Endpoint::Inference, "responses")
        .auth(AuthScheme::bearer("sk-test"))
        .build()?;
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_model(ModelId::new("gpt-test")?)?;
    Ok(OpenAiResponses::new(binding, caps()?)?)
}

pub fn anthropic_messages() -> Res<AnthropicMessages> {
    let profile = VendorProfile::builder()
        .provider(ProviderId::new("anthropic")?)
        .wire(WireFamily::new(WIRE_MESSAGES)?)
        .base_url("https://api.example.invalid/v1")
        .endpoint(Endpoint::Inference, "messages")
        .auth(AuthScheme::header("x-api-key", "sk-test"))
        .build()?;
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_model(ModelId::new("claude-test")?)?;
    Ok(AnthropicMessages::new(binding, caps()?)?)
}

pub fn gemini_generate() -> Res<GeminiGenerate> {
    let profile = VendorProfile::builder()
        .provider(ProviderId::new("google")?)
        .wire(WireFamily::new(WIRE_GENERATE)?)
        .base_url("https://api.example.invalid/v1beta")
        .endpoint(Endpoint::Inference, "models/{model}:streamGenerateContent")
        .auth(AuthScheme::header("x-goog-api-key", "sk-test"))
        .build()?;
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_model(ModelId::new("gemini-test")?)?;
    Ok(GeminiGenerate::new(binding, caps()?)?)
}

pub fn bedrock_converse() -> Res<BedrockConverse> {
    let profile = VendorProfile::builder()
        .preset(bedrock_presets::converse("us-east-1")?)
        .auth(AuthScheme::AwsSigV4(AwsSigV4::new(
            AwsCredentials::new("AKIDEXAMPLE", "secret"),
            AwsSigningConfig::new("us-east-1", "bedrock"),
        )))
        .build()?;
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_model(ModelId::new("anthropic.claude-test-v1:0")?)?;
    Ok(BedrockConverse::new(binding, caps()?)?)
}

pub fn encode_bytes<W: GenerationWire>(
    wire: &W,
    req: &ModelRequest,
    quirks: &Quirks,
) -> Res<(Vec<u8>, Value)> {
    let body = wire.request_body_with_quirks(req, quirks)?;
    let bytes = serde_json::to_vec(&body)?;
    Ok((bytes, body))
}
