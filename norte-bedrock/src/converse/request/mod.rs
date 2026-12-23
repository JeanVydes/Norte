//! Assembling the `Converse` body from a neutral request.
//!
//! The order is the wire's: the leading instructions become `system`, the rest
//! of the conversation becomes `messages`, and the parameters, tools, output
//! configuration and extensions fill the envelope. Every part that cannot be
//! expressed is a typed error, never an omission.

use norte_core::{ModelRef, ModelRequest, Result};
use norte_http::Quirks;
#[cfg(test)]
use serde_json::Value;

#[cfg(test)]
use crate::WIRE_CONVERSE;
use crate::continuity::BedrockContinuity;

mod cache;
mod calls;
mod extensions;
mod media;
mod messages;
mod params;
mod reasoning;
mod tools;

use cache::cache_ttl;
use calls::call_index;
use messages::{Boundaries, build_messages, system_blocks, system_messages};
use params::{check_reasoning, inference_config, output_config};
use tools::tool_config;

use super::types::request::{ConversePrompt, ConverseRequest, InferenceConfig};

/// Builds the wire body of one `ConverseStream` request.
///
/// # Errors
///
/// Returns a capability error when a requested parameter or control has no
/// field on this wire, and a codec error when a part cannot be expressed.
pub(super) fn prepare(
    model: &ModelRef,
    continuity: &BedrockContinuity,
    quirks: &Quirks,
    request: &ModelRequest,
) -> Result<ConverseRequest> {
    params::check_request(model, request)?;
    check_reasoning(model, request, quirks)?;
    messages::check_instruction_order(model, &request.messages)?;
    let ttl = cache_ttl(request)?;
    let boundaries: &[u32] = if quirks.contains(&norte_http::Quirk::NoPromptCacheBreakpoints) {
        &[]
    } else {
        &request.cache_boundaries
    };
    let instructions = system_messages(&request.messages);
    let conversation = request
        .messages
        .get(instructions.len()..)
        .unwrap_or_default();
    let calls = call_index(continuity, &request.messages);
    let system = system_blocks(instructions, boundaries, ttl.as_deref());
    let extensions = extensions::read(model, request)?;
    Ok(ConverseRequest {
        prompt: ConversePrompt {
            messages: build_messages(
                model,
                continuity,
                &calls,
                &request.messages,
                conversation,
                &Boundaries {
                    ends: boundaries,
                    offset: instructions.len(),
                    ttl: ttl.as_deref(),
                },
                quirks,
            )?,
            system: (!system.is_empty()).then_some(system),
            tool_config: tool_config(model, &request.tools, request.params.tool_choice.as_ref())?,
            additional_model_request_fields: extensions.additional_model_request_fields,
        },
        // No parameters at all is no object: the wire omits what the host did
        // not ask for, rather than sending an empty configuration.
        inference_config: {
            let config = inference_config(request, quirks);
            (config != InferenceConfig::default()).then_some(config)
        },
        output_config: output_config(request, quirks, None),
        extensions: extensions.generation,
    })
}

#[cfg(test)]
fn build(
    model: &ModelRef,
    continuity: &BedrockContinuity,
    quirks: &Quirks,
    request: &ModelRequest,
) -> Result<Value> {
    Ok(serde_json::to_value(prepare(
        model, continuity, quirks, request,
    )?)?)
}

#[cfg(test)]
mod tests {
    use norte_core::{GenerationCapabilities, Message, Modality, Model, ReasoningRequest};
    use norte_http::{
        AuthScheme, AwsCredentials, AwsSigV4, AwsSigningConfig, GenerationWire, ServiceBinding,
        VendorProfile,
    };

    use super::*;
    use crate::converse::BedrockConverse;
    use crate::presets;

    fn adapter() -> BedrockConverse {
        let profile = VendorProfile::builder()
            .preset(presets::converse("us-east-1").expect("preset"))
            .auth(AuthScheme::AwsSigV4(AwsSigV4::new(
                AwsCredentials::new("AKIDEXAMPLE", "secret"),
                AwsSigningConfig::new("us-east-1", "bedrock"),
            )))
            .build()
            .expect("profile");
        let binding = ServiceBinding::builder(profile)
            .build()
            .expect("service")
            .bind_model("anthropic.claude-sonnet-4-5-v1:0")
            .expect("model binding");
        BedrockConverse::new(binding, capabilities()).expect("adapter")
    }

    fn capabilities() -> GenerationCapabilities {
        GenerationCapabilities::builder()
            .input(Modality::Text)
            .output(Modality::Text)
            .build()
            .expect("valid test capabilities")
    }

    fn body(request: &ModelRequest) -> Value {
        let adapter = adapter();
        build(adapter.reference(), &continuity(), &Quirks::new(), request).expect("body")
    }

    fn continuity() -> BedrockContinuity {
        BedrockContinuity::new(
            norte_core::WireFamily::new(WIRE_CONVERSE).expect("family"),
            adapter().reference().clone(),
        )
    }

    #[test]
    fn a_system_message_is_the_system_field_and_a_user_message_is_a_turn() {
        let request = ModelRequest::new(
            adapter().reference().clone(),
            vec![
                Message::system("You are a coding assistant."),
                Message::user("Read Cargo.toml"),
            ],
        );
        let body = body(&request);
        assert_eq!(body["system"][0]["text"], "You are a coding assistant.");
        assert_eq!(body["messages"][0]["role"], "user");
        assert_eq!(body["messages"][0]["content"][0]["text"], "Read Cargo.toml");
        assert_eq!(body["messages"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn an_assistant_turn_and_a_tool_result_are_two_turns_of_two_roles() {
        let call = norte_core::CallId::new();
        let mut request = ModelRequest::new(
            adapter().reference().clone(),
            vec![
                Message::user("read it"),
                Message::new(
                    norte_core::Role::Assistant,
                    vec![norte_core::Part::ToolCall(norte_core::ToolCallPart {
                        call_id: call,
                        name: "read_file".parse().expect("name"),
                        arguments: serde_json::json!({ "path": "Cargo.toml" }),
                        continuity: None,
                    })],
                ),
                Message::tool(vec![norte_core::ToolResultPart::text(call, "contents")]),
            ],
        );
        request.tools = vec![norte_core::ToolSpec {
            name: "read_file".parse().expect("name"),
            description: "Read a file".to_owned(),
            kind: norte_core::ToolKind::Function,
            parameters: serde_json::json!({
                "type": "object",
                "properties": { "path": { "type": "string" } },
                "required": ["path"],
            }),
            declaration: None,
        }];
        let body = body(&request);
        assert_eq!(body["messages"][1]["role"], "assistant");
        assert_eq!(
            body["messages"][1]["content"][0]["toolUse"]["name"],
            "read_file"
        );
        assert_eq!(body["messages"][2]["role"], "user");
        assert_eq!(
            body["messages"][2]["content"][0]["toolResult"]["toolUseId"],
            call.to_string()
        );
        assert_eq!(
            body["toolConfig"]["tools"][0]["toolSpec"]["inputSchema"]["json"]["required"][0],
            "path"
        );
    }

    #[test]
    fn a_reasoning_budget_is_refused_because_the_wire_has_no_field() {
        let mut request =
            ModelRequest::new(adapter().reference().clone(), vec![Message::user("x")]);
        request.reasoning = ReasoningRequest::Budget(2048);
        let error = build(
            adapter().reference(),
            &continuity(),
            &Quirks::new(),
            &request,
        )
        .expect_err("budget");
        assert!(error.to_string().contains("budget"), "{error}");
    }

    #[test]
    fn a_seed_is_refused_because_the_wire_has_no_field() {
        // The parameter check is the adapter's, not the body builder's: a
        // body built directly would not see it.
        let adapter = adapter();
        let mut request = ModelRequest::new(adapter.reference().clone(), vec![Message::user("x")]);
        request.params.seed = Some(7);
        let error = <BedrockConverse as GenerationWire>::request_body_with_quirks(
            &adapter,
            &request,
            &Quirks::new(),
        )
        .expect_err("seed");
        assert!(error.to_string().contains("Seed"), "{error}");
    }

    #[test]
    fn stop_sequences_follow_the_quirk() {
        let mut request =
            ModelRequest::new(adapter().reference().clone(), vec![Message::user("x")]);
        request.params.stop_sequences = vec!["END".to_owned()];
        assert_eq!(body(&request)["inferenceConfig"]["stopSequences"][0], "END");
        let mut quirks = Quirks::new();
        quirks.insert(norte_http::Quirk::NoStopSequences);
        let adapter = adapter();
        let body = build(adapter.reference(), &continuity(), &quirks, &request).expect("body");
        assert!(body["inferenceConfig"].get("stopSequences").is_none());
    }
}
