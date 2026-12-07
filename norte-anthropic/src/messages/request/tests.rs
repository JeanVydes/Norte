use super::*;
use norte_core::{
    CallId, Capabilities, ContinuityAdapter, ExtensionPart, MimeType, ModelId, ProviderId,
    ProviderTool, ProviderToolCallPart, ProviderToolResultPart, Reasoning, ReasoningPart,
    ReasoningVisibility, ToolCallPart, ToolName, WireFamily,
};

use crate::WIRE_MESSAGES;
use serde_json::json;

fn model() -> ModelRef {
    ModelRef::new(
        ProviderId::new("anthropic").expect("provider"),
        ModelId::new("claude-sonnet-4").expect("model"),
    )
}

fn model_named(id: &str) -> ModelRef {
    ModelRef::new(
        ProviderId::new("anthropic").expect("provider"),
        ModelId::new(id).expect("model"),
    )
}

fn continuity() -> AnthropicContinuity {
    AnthropicContinuity::new(WireFamily::new(WIRE_MESSAGES).expect("family"), model())
}

fn continuity_for(model: &ModelRef) -> AnthropicContinuity {
    AnthropicContinuity::new(
        WireFamily::new(WIRE_MESSAGES).expect("family"),
        model.clone(),
    )
}

fn test_capabilities() -> Capabilities {
    Capabilities::builder()
        .reasoning(Reasoning {
            supported: true,
            can_disable: true,
            efforts: [
                ReasoningEffort::Minimal,
                ReasoningEffort::Low,
                ReasoningEffort::Medium,
                ReasoningEffort::High,
                ReasoningEffort::XHigh,
                ReasoningEffort::Max,
            ]
            .into_iter()
            .collect(),
            supports_budget: true,
            max_budget: None,
        })
        .build()
}

fn build(
    model: &ModelRef,
    continuity: &AnthropicContinuity,
    request: &ModelRequest,
) -> Result<Value> {
    super::build(model, continuity, &test_capabilities(), request)
}

fn build_count(
    model: &ModelRef,
    continuity: &AnthropicContinuity,
    request: &ModelRequest,
) -> Result<Value> {
    super::build_count(model, continuity, &test_capabilities(), request)
}

fn build_for(id: &str, request: &ModelRequest) -> Result<Value> {
    let model = model_named(id);
    let continuity = continuity_for(&model);
    super::build(&model, &continuity, &test_capabilities(), request)
}

fn build_for_with(id: &str, capabilities: &Capabilities, request: &ModelRequest) -> Result<Value> {
    let model = model_named(id);
    let continuity = continuity_for(&model);
    super::build(&model, &continuity, capabilities, request)
}

#[test]
fn leading_instructions_become_the_system_field() {
    let request = ModelRequest::new(
        model(),
        vec![Message::system("be terse"), Message::user("hi")],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["system"][0]["text"], "be terse");
    assert_eq!(body["messages"][0]["role"], "user");
    assert_eq!(body["messages"][0]["content"][0]["text"], "hi");
    assert_eq!(body["stream"], true);
}

#[test]
fn a_mid_run_instruction_becomes_a_user_turn() {
    let request = ModelRequest::new(
        model(),
        vec![
            Message::user("hello"),
            Message::assistant("hi"),
            Message::developer("switch to pirate mode"),
            Message::user("continue"),
        ],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert!(body.get("system").is_none());
    let messages = body["messages"].as_array().expect("messages");
    assert_eq!(messages.len(), 4);
    assert_eq!(messages[2]["role"], "user");
    assert_eq!(messages[2]["content"][0]["text"], "switch to pirate mode");
    assert_eq!(messages[3]["role"], "user");
}

#[test]
fn default_max_tokens_is_always_present() {
    let request = ModelRequest::new(model(), vec![Message::user("hi")]);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["max_tokens"], DEFAULT_MAX_TOKENS);
}

#[test]
fn every_reasoning_effort_maps_to_output_config() {
    for (effort, name) in [
        (ReasoningEffort::Minimal, "low"),
        (ReasoningEffort::Low, "low"),
        (ReasoningEffort::Medium, "medium"),
        (ReasoningEffort::High, "high"),
        (ReasoningEffort::XHigh, "xhigh"),
        (ReasoningEffort::Max, "max"),
    ] {
        let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
        request.reasoning = ReasoningRequest::Effort(effort);
        let body = build(&model(), &continuity(), &request).expect("build");
        assert_eq!(body["output_config"]["effort"], name);
    }
}

#[test]
fn a_reasoning_budget_enables_thinking() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.params.max_output_tokens = Some(8192);
    request.reasoning = ReasoningRequest::Budget(4096);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["thinking"]["type"], "enabled");
    assert_eq!(body["thinking"]["budget_tokens"], 4096);
    assert_eq!(body["thinking"]["display"], "summarized");
    assert!(
        body.get("output_config").is_none(),
        "the legacy budget and the current effort are different knobs"
    );
}

#[test]
fn an_adaptive_model_turns_effort_into_adaptive_thinking() {
    let mut request = ModelRequest::new(model_named("claude-opus-4-6"), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Effort(ReasoningEffort::High);
    let body = build_for("claude-opus-4-6", &request).expect("build");
    assert_eq!(body["output_config"]["effort"], "high");
    assert_eq!(body["thinking"]["type"], "adaptive");
    assert_eq!(body["thinking"]["display"], "summarized");
}

#[test]
fn a_45_effort_does_not_take_the_adaptive_object() {
    let mut request = ModelRequest::new(model_named("claude-opus-4-5"), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Effort(ReasoningEffort::High);
    let body = build_for("claude-opus-4-5", &request).expect("build");
    assert_eq!(body["output_config"]["effort"], "high");
    assert!(
        body.get("thinking").is_none(),
        "4.5 rejects adaptive thinking; a budget is how it thinks"
    );
}

#[test]
fn a_budget_keeps_extended_thinking_on_46() {
    let mut request =
        ModelRequest::new(model_named("claude-sonnet-4-6"), vec![Message::user("hi")]);
    request.params.max_output_tokens = Some(8192);
    request.reasoning = ReasoningRequest::Budget(4096);
    let body = build_for("claude-sonnet-4-6", &request).expect("build");
    assert_eq!(body["thinking"]["type"], "enabled");
    assert_eq!(body["thinking"]["budget_tokens"], 4096);
    assert!(body.get("output_config").is_none());
}

#[test]
fn a_disabled_request_turns_thinking_off() {
    let mut request = ModelRequest::new(model_named("claude-sonnet-5"), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Disabled;
    let body = build_for("claude-sonnet-5", &request).expect("build");
    assert_eq!(body["thinking"]["type"], "disabled");
    assert!(body["thinking"].get("display").is_none());
    assert!(body.get("output_config").is_none());
}

#[test]
fn a_budget_below_the_api_minimum_is_rejected() {
    let mut request = ModelRequest::new(model_named("claude-haiku-4-5"), vec![Message::user("hi")]);
    request.params.max_output_tokens = Some(8192);
    request.reasoning = ReasoningRequest::Budget(512);
    let error = build_for("claude-haiku-4-5", &request).expect_err("reject");
    assert!(error.to_string().contains("at least 1024"));
}

#[test]
fn a_budget_must_leave_room_under_max_tokens() {
    let mut request = ModelRequest::new(model_named("claude-haiku-4-5"), vec![Message::user("hi")]);
    request.params.max_output_tokens = Some(4096);
    request.reasoning = ReasoningRequest::Budget(4096);
    let error = build_for("claude-haiku-4-5", &request).expect_err("reject");
    assert!(error.to_string().contains("leave room"));
}

#[test]
fn a_budget_on_a_model_without_budget_support_is_an_error() {
    let mut capabilities = test_capabilities();
    capabilities.reasoning.supports_budget = false;
    let mut request = ModelRequest::new(model_named("claude-opus-4-7"), vec![Message::user("hi")]);
    request.params.max_output_tokens = Some(8192);
    request.reasoning = ReasoningRequest::Budget(4096);
    let error = build_for_with("claude-opus-4-7", &capabilities, &request).expect_err("reject");
    assert!(
        error
            .to_string()
            .contains("does not accept a thinking budget")
    );
}

#[test]
fn a_disabled_request_on_a_non_disableable_model_is_an_error() {
    let mut capabilities = test_capabilities();
    capabilities.reasoning.can_disable = false;
    let mut request =
        ModelRequest::new(model_named("claude-sonnet-5-5"), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Disabled;
    let error = build_for_with("claude-sonnet-5-5", &capabilities, &request).expect_err("reject");
    assert!(error.to_string().contains("does not allow thinking"));
}

#[test]
fn a_count_request_omits_the_reasoning_controls() {
    for reasoning in [
        ReasoningRequest::Effort(ReasoningEffort::Max),
        ReasoningRequest::Budget(4096),
    ] {
        let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
        request.reasoning = reasoning;
        let body = build_count(&model(), &continuity(), &request).expect("build");
        assert!(body.get("output_config").is_none());
        assert!(body.get("thinking").is_none());
    }
}

#[test]
fn cache_boundaries_mark_content_blocks() {
    let mut request = ModelRequest::new(model(), vec![Message::user("one"), Message::user("two")]);
    request.cache_boundaries = vec![2];
    let body = build(&model(), &continuity(), &request).expect("build");
    assert!(
        body["messages"][0]["content"][0]
            .get("cache_control")
            .is_none()
    );
    assert_eq!(
        body["messages"][1]["content"][0]["cache_control"]["type"],
        "ephemeral"
    );
}

#[test]
fn a_cache_ttl_extension_reaches_every_breakpoint() {
    let mut request = ModelRequest::new(
        model(),
        vec![Message::system("rules"), Message::user("one")],
    );
    request.cache_boundaries = vec![1, 2];
    request.extensions.insert(
        "anthropic.messages:cache_control_ttl".parse().expect("key"),
        json!("1h"),
    );

    let body = build(&model(), &continuity(), &request).expect("build");

    assert_eq!(body["system"][0]["cache_control"]["ttl"], "1h");
    assert_eq!(
        body["messages"][0]["content"][0]["cache_control"]["ttl"],
        "1h"
    );
    assert_eq!(body["system"][0]["cache_control"]["type"], "ephemeral");
}

#[test]
fn a_cache_ttl_that_is_not_one_of_the_two_is_the_default() {
    for ttl in [json!("2h"), json!(60), json!(null)] {
        let mut request = ModelRequest::new(model(), vec![Message::user("one")]);
        request.cache_boundaries = vec![1];
        request.extensions.insert(
            "anthropic.messages:cache_control_ttl".parse().expect("key"),
            ttl.clone(),
        );
        let body = build(&model(), &continuity(), &request).expect("build");
        let marker = &body["messages"][0]["content"][0]["cache_control"];
        assert_eq!(marker, &json!({ "type": "ephemeral" }), "{ttl}");
    }
}

#[test]
fn a_cache_boundary_never_lands_on_a_thinking_block() {
    let token = continuity()
        .build(&json!({
            "type": "thinking",
            "thinking": "why",
            "signature": "sig",
        }))
        .expect("token");
    let assistant = Message::new(
        Role::Assistant,
        vec![
            Part::Reasoning(ReasoningPart {
                visibility: ReasoningVisibility::Full,
                text: "why".to_owned(),
                continuity: Some(token),
            }),
            Part::text("answer"),
        ],
    );
    let mut request = ModelRequest::new(model(), vec![assistant]);
    request.cache_boundaries = vec![1];
    let body = build(&model(), &continuity(), &request).expect("build");
    assert!(
        body["messages"][0]["content"][0]
            .get("cache_control")
            .is_none(),
        "thinking blocks cannot carry cache_control"
    );
    assert_eq!(
        body["messages"][0]["content"][1]["cache_control"]["type"],
        "ephemeral"
    );
}

#[test]
fn a_thinking_only_message_gets_no_cache_marker() {
    let token = continuity()
        .build(&json!({
            "type": "thinking",
            "thinking": "why",
            "signature": "sig",
        }))
        .expect("token");
    let assistant = Message::new(
        Role::Assistant,
        vec![Part::Reasoning(ReasoningPart {
            visibility: ReasoningVisibility::Full,
            text: "why".to_owned(),
            continuity: Some(token),
        })],
    );
    let mut request = ModelRequest::new(model(), vec![assistant]);
    request.cache_boundaries = vec![1];
    let body = build(&model(), &continuity(), &request).expect("build");
    assert!(
        body["messages"][0]["content"][0]
            .get("cache_control")
            .is_none()
    );
}

#[test]
fn a_boundary_on_the_system_prefix_marks_the_system_block() {
    let mut request =
        ModelRequest::new(model(), vec![Message::system("rules"), Message::user("hi")]);
    request.cache_boundaries = vec![1];
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["system"][0]["cache_control"]["type"], "ephemeral");
}

#[test]
fn tool_use_and_tool_result_reuse_the_vendor_id() {
    let call_id = CallId::new();
    let token = continuity()
        .build(&serde_json::json!({ "tool_use_id": "toolu_1" }))
        .expect("token");
    let assistant = Message::new(
        Role::Assistant,
        vec![Part::ToolCall(ToolCallPart {
            call_id,
            name: "lookup".parse().expect("valid tool name"),
            arguments: serde_json::json!({ "q": 1 }),
            continuity: Some(token),
        })],
    );
    let tool = Message::new(
        Role::Tool,
        vec![Part::ToolResult(ToolResultPart::text(call_id, "42"))],
    );
    let request = ModelRequest::new(model(), vec![assistant, tool]);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["messages"][0]["role"], "assistant");
    assert_eq!(body["messages"][0]["content"][0]["type"], "tool_use");
    assert_eq!(body["messages"][0]["content"][0]["id"], "toolu_1");
    assert_eq!(body["messages"][1]["role"], "user");
    assert_eq!(body["messages"][1]["content"][0]["type"], "tool_result");
    assert_eq!(body["messages"][1]["content"][0]["tool_use_id"], "toolu_1");
    assert_eq!(body["messages"][1]["content"][0]["content"], "42");
}

#[test]
fn a_tool_result_sends_text_and_falls_back_to_structured() {
    let call_id = CallId::new();
    let rendered = ToolResultPart {
        call_id,
        parts: vec![Part::text("rendered text")],
        structured: Some(serde_json::json!({ "answer": 42 })),
        is_error: false,
    };
    let request = ModelRequest::new(
        model(),
        vec![Message::new(Role::Tool, vec![Part::ToolResult(rendered)])],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(
        body["messages"][0]["content"][0]["content"],
        "rendered text"
    );

    let structured_only = ToolResultPart {
        call_id,
        parts: Vec::new(),
        structured: Some(serde_json::json!({ "answer": 42 })),
        is_error: false,
    };
    let request = ModelRequest::new(
        model(),
        vec![Message::new(
            Role::Tool,
            vec![Part::ToolResult(structured_only)],
        )],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(
        body["messages"][0]["content"][0]["content"],
        "{\"answer\":42}"
    );
}

#[test]
fn a_tool_result_carries_media_in_its_content_blocks() {
    let call_id = CallId::new();
    let result = ToolResultPart {
        call_id,
        parts: vec![
            Part::text("the chart"),
            Part::Media(MediaPart::new(
                MediaKind::Image,
                MediaSource::Inline(vec![1, 2, 3]),
                MimeType::new("image/png").expect("mime"),
            )),
        ],
        structured: None,
        is_error: false,
    };
    let request = ModelRequest::new(
        model(),
        vec![Message::new(Role::Tool, vec![Part::ToolResult(result)])],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    let content = &body["messages"][0]["content"][0]["content"];
    assert_eq!(content[0]["type"], "text");
    assert_eq!(content[0]["text"], "the chart");
    assert_eq!(content[1]["type"], "image");
    assert_eq!(content[1]["source"]["media_type"], "image/png");
    assert_eq!(content[1]["source"]["data"], "AQID");
}

#[test]
fn a_structured_only_tool_result_with_media_keeps_the_json() {
    let call_id = CallId::new();
    let result = ToolResultPart {
        call_id,
        parts: vec![Part::Media(MediaPart::new(
            MediaKind::Image,
            MediaSource::Inline(vec![1, 2, 3]),
            MimeType::new("image/png").expect("mime"),
        ))],
        structured: Some(serde_json::json!({ "answer": 42 })),
        is_error: false,
    };
    let request = ModelRequest::new(
        model(),
        vec![Message::new(Role::Tool, vec![Part::ToolResult(result)])],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    let content = &body["messages"][0]["content"][0]["content"];
    assert_eq!(content[0]["type"], "text");
    assert_eq!(content[0]["text"], "{\"answer\":42}");
    assert_eq!(content[1]["type"], "image");
}

#[test]
fn thinking_blocks_are_replayed_verbatim() {
    let block = serde_json::json!({
        "type": "thinking",
        "thinking": "why",
        "signature": "sig",
    });
    let token = continuity().build(&block).expect("token");
    let assistant = Message::new(
        Role::Assistant,
        vec![Part::Reasoning(ReasoningPart {
            visibility: ReasoningVisibility::Full,
            text: "why".to_owned(),
            continuity: Some(token),
        })],
    );
    let request = ModelRequest::new(model(), vec![assistant, Message::user("again")]);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["messages"][0]["content"][0], block);
}

#[test]
fn provider_tool_blocks_are_replayed_verbatim() {
    let call_block = serde_json::json!({
        "type": "server_tool_use",
        "id": "srvtoolu_1",
        "name": "web_search",
        "input": {"query": "rust"},
    });
    let result_block = serde_json::json!({
        "type": "web_search_tool_result",
        "tool_use_id": "srvtoolu_1",
        "content": [{"type": "web_search_result", "url": "https://rust-lang.org"}],
    });
    let adapter = continuity();
    let call_id = CallId::new();
    let tool = ProviderTool {
        namespace: "anthropic".to_owned(),
        name: "web_search".to_owned(),
    };
    let assistant = Message::new(
        Role::Assistant,
        vec![
            Part::ProviderToolCall(ProviderToolCallPart {
                call_id,
                tool: tool.clone(),
                input: call_block["input"].clone(),
                continuity: Some(adapter.build(&call_block).expect("call token")),
            }),
            Part::ProviderToolResult(ProviderToolResultPart {
                call_id,
                tool,
                output: result_block["content"].clone(),
                citations: Vec::new(),
                continuity: Some(adapter.build(&result_block).expect("result token")),
            }),
        ],
    );
    let request = ModelRequest::new(model(), vec![assistant]);
    let body = build(&model(), &adapter, &request).expect("build");
    assert_eq!(body["messages"][0]["content"][0], call_block);
    assert_eq!(body["messages"][0]["content"][1], result_block);
}

#[test]
fn inline_image_becomes_a_base64_source() {
    let media = MediaPart::new(
        MediaKind::Image,
        MediaSource::Inline(vec![1, 2, 3]),
        MimeType::new("image/png").expect("mime"),
    );
    let request = ModelRequest::new(
        model(),
        vec![Message::new(Role::User, vec![Part::Media(media)])],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["messages"][0]["content"][0]["type"], "image");
    assert_eq!(
        body["messages"][0]["content"][0]["source"]["type"],
        "base64"
    );
    assert_eq!(
        body["messages"][0]["content"][0]["source"]["media_type"],
        "image/png"
    );
}

#[test]
fn function_tools_use_input_schema() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.tools = vec![ToolSpec {
        name: ToolName::new("lookup").expect("tool"),
        description: "Look up a value".to_owned(),
        kind: ToolKind::Function,
        parameters: serde_json::json!({ "type": "object" }),
        declaration: None,
    }];
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["tools"][0]["name"], "lookup");
    assert_eq!(body["tools"][0]["input_schema"]["type"], "object");
}

#[test]
fn a_provider_tool_is_emitted_verbatim() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.tools = vec![ToolSpec {
        name: ToolName::new("web_search").expect("tool"),
        description: "provider tool".to_owned(),
        kind: ToolKind::ProviderSchema,
        parameters: serde_json::json!({ "type": "object" }),
        declaration: Some(serde_json::json!({
            "type": "web_search_20250305",
            "name": "web_search",
        })),
    }];
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["tools"][0]["type"], "web_search_20250305");
}

#[test]
fn a_provider_tool_without_a_declaration_is_a_typed_error() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.tools = vec![ToolSpec {
        name: ToolName::new("web_search").expect("tool"),
        description: "provider tool".to_owned(),
        kind: ToolKind::ProviderSchema,
        parameters: serde_json::json!({ "type": "object" }),
        declaration: None,
    }];
    let error = build(&model(), &continuity(), &request).expect_err("error");
    assert!(matches!(error, Error::Capability { .. }));
}

#[test]
fn user_message_extensions_round_trip_verbatim() {
    let block = serde_json::json!({
        "type": "server_tool_use",
        "id": "srvtoolu_1",
        "name": "web_search",
        "input": { "query": "rust" },
    });
    let request = ModelRequest::new(
        model(),
        vec![Message::new(
            Role::User,
            vec![Part::Extension(ExtensionPart {
                namespace: "anthropic".to_owned(),
                data: block.clone(),
            })],
        )],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["messages"][0]["content"][0], block);
}

#[test]
fn count_tokens_body_omits_generation_parameters() {
    let mut request =
        ModelRequest::new(model(), vec![Message::system("rules"), Message::user("hi")]);
    request.params.temperature = Some(0.5);
    request.params.max_output_tokens = Some(64);
    let body = build_count(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["model"], "claude-sonnet-4");
    assert_eq!(body["system"][0]["text"], "rules");
    assert_eq!(body["messages"][0]["content"][0]["text"], "hi");
    assert!(body.get("max_tokens").is_none());
    assert!(body.get("stream").is_none());
    assert!(body.get("temperature").is_none());
}

#[test]
fn audio_media_is_rejected() {
    let media = MediaPart::new(
        MediaKind::Audio,
        MediaSource::Inline(vec![1]),
        MimeType::new("audio/wav").expect("mime"),
    );
    let request = ModelRequest::new(
        model(),
        vec![Message::new(Role::User, vec![Part::Media(media)])],
    );
    assert!(build(&model(), &continuity(), &request).is_err());
}

#[test]
fn video_media_is_rejected() {
    let media = MediaPart::new(
        MediaKind::Video,
        MediaSource::Inline(vec![1]),
        MimeType::new("video/mp4").expect("mime"),
    );
    let request = ModelRequest::new(
        model(),
        vec![Message::new(Role::User, vec![Part::Media(media)])],
    );
    assert!(build(&model(), &continuity(), &request).is_err());
}

#[test]
fn continuity_adapter_is_used_for_the_call_index() {
    let token = continuity()
        .build(&serde_json::json!({ "tool_use_id": "toolu_9" }))
        .expect("token");
    let call_id = CallId::new();
    let assistant = Message::new(
        Role::Assistant,
        vec![Part::ToolCall(ToolCallPart {
            call_id,
            name: "x".parse().expect("valid tool name"),
            arguments: serde_json::json!({}),
            continuity: Some(token),
        })],
    );
    let request = ModelRequest::new(model(), vec![assistant]);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["messages"][0]["content"][0]["id"], "toolu_9");
}

#[test]
fn a_tool_choice_is_spelled_for_this_wire() {
    let tool = ToolSpec {
        name: ToolName::new("lookup").expect("tool"),
        description: "Look up a value".to_owned(),
        kind: ToolKind::Function,
        parameters: serde_json::json!({ "type": "object" }),
        declaration: None,
    };
    for (choice, kind) in [
        (ToolChoice::Auto, "auto"),
        (ToolChoice::None, "none"),
        (ToolChoice::Required, "any"),
    ] {
        let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
        request.tools = vec![tool.clone()];
        request.params.tool_choice = Some(choice);
        let body = build(&model(), &continuity(), &request).expect("build");
        assert_eq!(body["tool_choice"]["type"], kind);
    }

    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.tools = vec![tool];
    request.params.tool_choice = Some(ToolChoice::Tool(ToolName::new("lookup").expect("name")));
    request.params.disable_parallel_tool_use = Some(true);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["tool_choice"]["type"], "tool");
    assert_eq!(body["tool_choice"]["name"], "lookup");
    assert_eq!(body["tool_choice"]["disable_parallel_tool_use"], true);
}

#[test]
fn vendor_extras_are_spliced_into_the_body() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.extensions.insert(
        "anthropic.messages:metadata"
            .parse()
            .expect("extension key"),
        serde_json::json!({ "trace": "x" }),
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["metadata"]["trace"], "x");
}

#[test]
fn a_vendor_extra_may_not_override_adapter_state() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.extensions.insert(
        "anthropic.messages:model".parse().expect("extension key"),
        serde_json::json!("other"),
    );
    let error = build(&model(), &continuity(), &request).expect_err("collision");
    assert!(matches!(error, Error::Capability { .. }));
}
