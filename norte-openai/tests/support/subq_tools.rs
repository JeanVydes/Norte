#![allow(
    dead_code,
    reason = "each integration test target imports only the tool helpers it exercises"
)]

use std::error::Error;

use futures_util::StreamExt;
use norte_core::{
    Feature, GenerationCapabilities, Message, Modality, Model, ModelRequest, Part, Reasoning,
    ReasoningEffort, ReasoningRequest, StreamAccumulator, StreamEvent, StreamLimits,
    StructuredOutputMode, ToolCallPart, ToolKind, ToolName, ToolSpec, Usage,
};
use norte_http::{HttpClient, HttpMethod, HttpRequest, VendorProfile};
use norte_openai::{
    OpenAiChat, OpenAiResponses, ResponsesContinuation, ResponsesOptions, WIRE_CHAT,
};
use serde_json::{Value, json};

#[path = "subq_live.rs"]
mod subq_live_support;

pub(super) use subq_live_support::{model_binding, subq_profile, subq_reference};

pub(super) fn chat_model(parallel: bool) -> Result<OpenAiChat, Box<dyn Error>> {
    let mut builder = GenerationCapabilities::builder()
        .input(Modality::Text)
        .output(Modality::Text)
        .tool_kind(ToolKind::Function)
        .feature(Feature::ForcedToolChoice)
        .reasoning(
            Reasoning::builder()
                .supported(true)
                .effort(ReasoningEffort::Low)
                .build()?,
        )
        .structured_output(StructuredOutputMode::JsonSchema);
    if parallel {
        builder = builder.feature(Feature::ParallelToolCalls);
    }
    Ok(OpenAiChat::new(
        model_binding(subq_reference()?, subq_profile(WIRE_CHAT)?)?,
        builder.build()?,
    )?)
}

pub(super) fn function_tool(
    name: &str,
    description: &str,
    parameters: Value,
) -> Result<ToolSpec, Box<dyn Error>> {
    Ok(ToolSpec {
        name: ToolName::new(name)?,
        description: description.to_owned(),
        kind: ToolKind::Function,
        parameters,
        declaration: None,
    })
}

pub(super) fn empty_object_schema() -> Value {
    json!({"type":"object","properties":{},"additionalProperties":false})
}

pub(super) fn request(
    model: &OpenAiChat,
    messages: Vec<Message>,
    tools: Vec<ToolSpec>,
) -> ModelRequest {
    let mut request = ModelRequest::new(model.reference().clone(), messages);
    request.tools = tools;
    request.params.max_output_tokens = Some(512);
    request.reasoning = ReasoningRequest::Effort(ReasoningEffort::Low);
    request
}

pub(super) async fn collect(
    model: &OpenAiChat,
    request: ModelRequest,
) -> Result<norte_core::Accumulated, Box<dyn Error>> {
    let mut stream = model.stream(request).await?;
    let mut accumulator = StreamAccumulator::new(StreamLimits::default());
    while let Some(event) = stream.next().await {
        match event? {
            StreamEvent::Continuity { index, fragment } => {
                accumulator.merge_continuity(index, fragment, Model::continuity(model))?;
            }
            other => {
                accumulator.apply(other)?;
            }
        }
    }
    Ok(accumulator.finish()?)
}

pub(super) async fn collect_responses(
    model: &OpenAiResponses,
    request: ModelRequest,
    continuation: Option<ResponsesContinuation<'_>>,
    tool_call_history: &[Message],
    conversation_ids: &mut Vec<String>,
) -> Result<ResponseTurn, Box<dyn Error>> {
    let options = ResponsesOptions {
        store: true,
        continuation,
        tool_call_history,
    };
    let mut stream = model.stream_with_options(request, options).await?;
    let mut accumulator = StreamAccumulator::new(StreamLimits::default());
    let mut response_id = None;
    while let Some(event) = stream.next().await {
        let event = event?;
        if let StreamEvent::ResponseMetadata {
            provider_response_id,
            provider_conversation_id,
            ..
        } = &event
        {
            response_id.clone_from(provider_response_id);
            if let Some(id) = provider_conversation_id {
                let is_new =
                    safe_conversation_id(id) && !conversation_ids.iter().any(|owned| owned == id);
                if is_new {
                    conversation_ids.push(id.clone());
                }
            }
        }
        match event {
            StreamEvent::Continuity { index, fragment } => {
                accumulator.merge_continuity(index, fragment, Model::continuity(model))?;
            }
            other => {
                accumulator.apply(other)?;
            }
        }
    }
    let result = accumulator.finish()?;
    Ok(ResponseTurn {
        parts: result.parts,
        usage: result.usage,
        response_id,
    })
}

pub(super) fn safe_conversation_id(id: &str) -> bool {
    id.starts_with("conv_")
        && id.len() < 160
        && id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
}

pub(super) async fn delete_conversations(
    profile: &VendorProfile,
    ids: &[String],
) -> Result<(), Box<dyn Error>> {
    let client = HttpClient::new()?;
    let mut failed = false;
    for id in ids {
        let request = HttpRequest::on(profile, HttpMethod::Delete, &format!("conversations/{id}"))?;
        if client.send_json(request).await.is_err() {
            failed = true;
        }
    }
    if failed {
        return Err("failed to delete an owned SubQ conversation".into());
    }
    Ok(())
}

pub(super) struct ResponseTurn {
    pub(super) parts: Vec<Part>,
    pub(super) usage: Usage,
    pub(super) response_id: Option<String>,
}

pub(super) fn tool_calls(parts: Vec<Part>) -> Vec<ToolCallPart> {
    parts
        .into_iter()
        .filter_map(|part| match part {
            Part::ToolCall(call) => Some(call),
            _ => None,
        })
        .collect()
}

pub(super) fn error_class(error: &(dyn Error + 'static)) -> &'static str {
    let Some(error) = error.downcast_ref::<norte_core::Error>() else {
        return "transport_or_sdk_error";
    };
    match error {
        norte_core::Error::Provider(provider) if provider.status == Some(429) => "rate_limited",
        norte_core::Error::Provider(provider) if provider.status == Some(401) => {
            "authentication_rejected"
        }
        norte_core::Error::Provider(provider) if provider.status == Some(403) => {
            "permission_or_quota_rejected"
        }
        norte_core::Error::Provider(_) => "provider_error",
        norte_core::Error::InvalidInput(message) if message.contains("original tool call") => {
            "missing_original_tool_call"
        }
        norte_core::Error::InvalidInput(_) => "invalid_input",
        norte_core::Error::Capability { .. } => "capability_error",
        norte_core::Error::ContinuityBlocked(_) => "continuity_blocked",
        norte_core::Error::Codec(_) => "codec_error",
        norte_core::Error::Cancelled => "cancelled",
        norte_core::Error::LimitExceeded { .. } => "limit_exceeded",
        _ => "sdk_error",
    }
}
