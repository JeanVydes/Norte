use super::*;
use norte_core::{
    ContinuityAdapter, MediaKind, MimeType, ModelId, ProviderId, ProviderTool,
    ProviderToolCallPart, ProviderToolResultPart, ReasoningPart, ReasoningVisibility, ToolCallPart,
    ToolName, WireFamily,
};

use crate::WIRE_GENERATE;
use serde_json::json;

fn model() -> ModelRef {
    ModelRef::new(
        ProviderId::new("google").expect("provider"),
        ModelId::new("gemini-2.5-pro").expect("model"),
    )
}

fn continuity() -> GeminiContinuity {
    GeminiContinuity::new(WireFamily::new(WIRE_GENERATE).expect("family"), model())
}

#[test]
fn leading_instructions_become_the_system_instruction() {
    let request = ModelRequest::new(
        model(),
        vec![Message::system("be terse"), Message::user("hi")],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["systemInstruction"]["parts"][0]["text"], "be terse");
    assert_eq!(body["contents"][0]["role"], "user");
    assert_eq!(body["contents"][0]["parts"][0]["text"], "hi");
}

#[test]
fn a_mid_run_instruction_merges_into_the_user_turn() {
    let request = ModelRequest::new(
        model(),
        vec![
            Message::user("hello"),
            Message::assistant("hi"),
            Message::system("be terse"),
            Message::user("continue"),
        ],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert!(body.get("systemInstruction").is_none());
    let contents = body["contents"].as_array().expect("contents");
    assert_eq!(contents.len(), 3);
    assert_eq!(contents[2]["role"], "user");
    assert_eq!(contents[2]["parts"].as_array().expect("parts").len(), 2);
}

#[test]
fn a_model_turn_uses_the_model_role() {
    let request = ModelRequest::new(
        model(),
        vec![Message::user("hi"), Message::assistant("hello")],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["contents"][1]["role"], "model");
}

#[test]
fn tool_call_replays_verbatim_with_its_signature() {
    let part = serde_json::json!({
        "functionCall": { "name": "lookup", "args": { "q": 1 } },
        "thoughtSignature": "sig",
    });
    let token = continuity().build(&part).expect("token");
    let assistant = Message::new(
        Role::Assistant,
        vec![Part::ToolCall(ToolCallPart {
            call_id: CallId::new(),
            name: "lookup".parse().expect("valid tool name"),
            arguments: serde_json::json!({ "q": 1 }),
            continuity: Some(token),
        })],
    );
    let request = ModelRequest::new(model(), vec![Message::user("go"), assistant]);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["contents"][1]["parts"][0], part);
}

#[test]
fn provider_code_execution_replays_verbatim() {
    let call = serde_json::json!({
        "executableCode": { "language": "PYTHON", "code": "1+1" },
    });
    let result = serde_json::json!({
        "codeExecutionResult": { "outcome": "OUTCOME_OK", "output": "2" },
    });
    let call_id = CallId::new();
    let tool = ProviderTool {
        namespace: "google".to_owned(),
        name: "code_execution".to_owned(),
    };
    let assistant = Message::new(
        Role::Assistant,
        vec![
            Part::ProviderToolCall(ProviderToolCallPart {
                call_id,
                tool: tool.clone(),
                input: call["executableCode"].clone(),
                continuity: Some(continuity().build(&call).expect("call token")),
            }),
            Part::ProviderToolResult(ProviderToolResultPart {
                call_id,
                tool,
                output: result["codeExecutionResult"].clone(),
                citations: Vec::new(),
                continuity: Some(continuity().build(&result).expect("result token")),
            }),
        ],
    );
    let request = ModelRequest::new(model(), vec![Message::user("go"), assistant]);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["contents"][1]["parts"][0], call);
    assert_eq!(body["contents"][1]["parts"][1], result);
}

#[test]
fn tool_result_becomes_a_function_response() {
    let call_id = CallId::new();
    let token = continuity()
        .build(&serde_json::json!({
            "functionCall": { "name": "lookup", "args": {} },
        }))
        .expect("token");
    let assistant = Message::new(
        Role::Assistant,
        vec![Part::ToolCall(ToolCallPart {
            call_id,
            name: "lookup".parse().expect("valid tool name"),
            arguments: serde_json::json!({}),
            continuity: Some(token),
        })],
    );
    let tool = Message::new(
        Role::Tool,
        vec![Part::ToolResult(ToolResultPart::text(call_id, "42"))],
    );
    let request = ModelRequest::new(model(), vec![assistant, tool]);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["contents"][1]["role"], "user");
    assert_eq!(
        body["contents"][1]["parts"][0]["functionResponse"]["name"],
        "lookup"
    );
    assert_eq!(
        body["contents"][1]["parts"][0]["functionResponse"]["response"]["result"],
        "42"
    );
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
    let tool = Message::new(Role::Tool, vec![Part::ToolResult(rendered)]);
    let request = ModelRequest::new(model(), vec![tool]);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(
        body["contents"][0]["parts"][0]["functionResponse"]["response"]["result"],
        "rendered text"
    );

    let structured_only = ToolResultPart {
        call_id,
        parts: Vec::new(),
        structured: Some(serde_json::json!({ "answer": 42 })),
        is_error: false,
    };
    let tool = Message::new(Role::Tool, vec![Part::ToolResult(structured_only)]);
    let request = ModelRequest::new(model(), vec![tool]);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(
        body["contents"][0]["parts"][0]["functionResponse"]["response"]["result"],
        serde_json::json!({ "answer": 42 })
    );
}

#[test]
fn a_tool_result_carries_inline_media_in_its_parts() {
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
        structured: Some(serde_json::json!({ "rows": 12 })),
        is_error: false,
    };
    let tool = Message::new(Role::Tool, vec![Part::ToolResult(result)]);
    let request = ModelRequest::new(model(), vec![tool]);
    let body = build(&model(), &continuity(), &request).expect("build");
    let response = &body["contents"][0]["parts"][0]["functionResponse"];
    assert_eq!(response["response"]["result"], "the chart");
    assert_eq!(response["parts"][0]["inlineData"]["mimeType"], "image/png");
    assert_eq!(response["parts"][0]["inlineData"]["data"], "AQID");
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
        structured: Some(serde_json::json!({ "rows": 12 })),
        is_error: false,
    };
    let tool = Message::new(Role::Tool, vec![Part::ToolResult(result)]);
    let request = ModelRequest::new(model(), vec![tool]);
    let body = build(&model(), &continuity(), &request).expect("build");
    let response = &body["contents"][0]["parts"][0]["functionResponse"];
    assert_eq!(
        response["response"]["result"],
        serde_json::json!({ "rows": 12 })
    );
    assert_eq!(response["parts"][0]["inlineData"]["mimeType"], "image/png");
}

#[test]
fn media_from_a_url_in_a_tool_result_is_a_typed_error() {
    let call_id = CallId::new();
    let result = ToolResultPart {
        call_id,
        parts: vec![Part::Media(MediaPart::new(
            MediaKind::Image,
            MediaSource::Url("https://example.test/a.png".to_owned()),
            MimeType::new("image/png").expect("mime"),
        ))],
        structured: None,
        is_error: false,
    };
    let tool = Message::new(Role::Tool, vec![Part::ToolResult(result)]);
    let request = ModelRequest::new(model(), vec![tool]);
    let error = build(&model(), &continuity(), &request).expect_err("refused");
    assert!(
        matches!(error, Error::Capability { ref feature, .. } if feature.contains("tool result")),
        "unexpected error: {error}"
    );
}

#[test]
fn consecutive_same_role_turns_merge() {
    let request = ModelRequest::new(model(), vec![Message::user("a"), Message::user("b")]);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["contents"].as_array().expect("contents").len(), 1);
    assert_eq!(body["contents"][0]["parts"][1]["text"], "b");
}

#[test]
fn inline_image_uses_inline_data() {
    let media = MediaPart::new(
        MediaKind::Image,
        MediaSource::Inline(vec![1, 2, 3]),
        norte_core::MimeType::new("image/png").expect("mime"),
    );
    let request = ModelRequest::new(
        model(),
        vec![Message::new(Role::User, vec![Part::Media(media)])],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(
        body["contents"][0]["parts"][0]["inlineData"]["mimeType"],
        "image/png"
    );
    assert_eq!(
        body["contents"][0]["parts"][0]["inlineData"]["data"],
        "AQID"
    );
}

#[test]
fn audio_and_video_use_inline_data() {
    let audio = MediaPart::new(
        MediaKind::Audio,
        MediaSource::Inline(vec![1, 2, 3]),
        norte_core::MimeType::new("audio/wav").expect("mime"),
    );
    let video = MediaPart::new(
        MediaKind::Video,
        MediaSource::Url("https://example.test/a.mp4".to_owned()),
        norte_core::MimeType::new("video/mp4").expect("mime"),
    );
    let request = ModelRequest::new(
        model(),
        vec![Message::new(
            Role::User,
            vec![Part::Media(audio), Part::Media(video)],
        )],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(
        body["contents"][0]["parts"][0]["inlineData"]["mimeType"],
        "audio/wav"
    );
    assert_eq!(
        body["contents"][0]["parts"][1]["fileData"]["mimeType"],
        "video/mp4"
    );
}

#[test]
fn tools_use_function_declarations() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.tools = vec![ToolSpec {
        name: ToolName::new("lookup").expect("tool"),
        description: "Look up a value".to_owned(),
        kind: ToolKind::Function,
        parameters: serde_json::json!({ "type": "object" }),
        declaration: None,
    }];
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(
        body["tools"][0]["functionDeclarations"][0]["name"],
        "lookup"
    );
}

#[test]
fn tool_schemas_are_rewritten_for_the_api() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.tools = vec![ToolSpec {
        name: ToolName::new("lookup").expect("tool"),
        description: "Look up a value".to_owned(),
        kind: ToolKind::Function,
        parameters: json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "title": "LookupArgs",
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "when": { "type": ["string", "null"], "examples": ["now"] },
                "mode": {
                    "oneOf": [
                        { "type": "string", "const": "fast" },
                        { "type": "string", "const": "slow" }
                    ]
                },
                "env": {
                    "type": "object",
                    "additionalProperties": { "type": "string" }
                }
            },
            "required": ["when"]
        }),
        declaration: None,
    }];
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(
        body["tools"][0]["functionDeclarations"][0]["parameters"],
        json!({
            "title": "LookupArgs",
            "type": "object",
            "properties": {
                "when": { "type": "string", "nullable": true, "example": "now" },
                "mode": {
                    "anyOf": [
                        { "type": "string", "enum": ["fast"] },
                        { "type": "string", "enum": ["slow"] }
                    ]
                },
                "env": { "type": "object" }
            },
            "required": ["when"]
        })
    );
}

#[test]
fn structured_output_schemas_are_rewritten_for_the_api() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.params.output_schema = Some(json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "count": { "type": ["integer", "null"], "format": "uint64" }
        }
    }));
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(
        body["generationConfig"]["responseSchema"],
        json!({
            "type": "object",
            "properties": {
                "count": { "type": "integer", "format": "uint64", "nullable": true }
            }
        })
    );
}

#[test]
fn provider_tools_are_separate_entries() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.tools = vec![
        ToolSpec {
            name: ToolName::new("lookup").expect("tool"),
            description: "Look up a value".to_owned(),
            kind: ToolKind::Function,
            parameters: serde_json::json!({ "type": "object" }),
            declaration: None,
        },
        ToolSpec {
            name: ToolName::new("google_search").expect("tool"),
            description: "provider tool".to_owned(),
            kind: ToolKind::ProviderExecuted,
            parameters: serde_json::json!({ "type": "object" }),
            declaration: Some(serde_json::json!({ "googleSearch": {} })),
        },
    ];
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(
        body["tools"][0]["functionDeclarations"][0]["name"],
        "lookup"
    );
    assert_eq!(body["tools"][1], serde_json::json!({ "googleSearch": {} }));
}

#[test]
fn a_provider_tool_without_a_declaration_is_a_typed_error() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.tools = vec![ToolSpec {
        name: ToolName::new("google_search").expect("tool"),
        description: "provider tool".to_owned(),
        kind: ToolKind::ProviderExecuted,
        parameters: serde_json::json!({ "type": "object" }),
        declaration: None,
    }];
    let error = build(&model(), &continuity(), &request).expect_err("error");
    assert!(matches!(error, Error::Capability { .. }));
}

#[test]
fn structured_output_sets_response_schema() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.params.output_schema = Some(serde_json::json!({ "type": "object" }));
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(
        body["generationConfig"]["responseMimeType"],
        "application/json"
    );
    assert_eq!(body["generationConfig"]["responseSchema"]["type"], "object");
}

#[test]
fn count_tokens_body_omits_generation_config() {
    let mut request =
        ModelRequest::new(model(), vec![Message::system("rules"), Message::user("hi")]);
    request.params.temperature = Some(0.5);
    request.reasoning = ReasoningRequest::Budget(256);
    let body = build_count(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["systemInstruction"]["parts"][0]["text"], "rules");
    assert_eq!(body["contents"][0]["parts"][0]["text"], "hi");
    assert!(body.get("generationConfig").is_none());
}

#[test]
fn cache_body_qualifies_the_model_and_carries_the_prompt() {
    let request = ModelRequest::new(model(), vec![Message::system("rules"), Message::user("hi")]);
    let body = build_cache(&model(), &continuity(), &request, "3600s").expect("build");
    assert_eq!(body["model"], "models/gemini-2.5-pro");
    assert_eq!(body["ttl"], "3600s");
    assert_eq!(body["systemInstruction"]["parts"][0]["text"], "rules");
    assert_eq!(body["contents"][0]["role"], "user");
    assert!(body.get("generationConfig").is_none());
}

#[test]
fn thinking_config_follows_the_request() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Budget(1024);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(
        body["generationConfig"]["thinkingConfig"]["thinkingBudget"],
        1024
    );
    assert_eq!(
        body["generationConfig"]["thinkingConfig"]["includeThoughts"],
        true
    );
}

#[test]
fn top_efforts_use_geminies_highest_level() {
    for effort in [ReasoningEffort::XHigh, ReasoningEffort::Max] {
        let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
        request.reasoning = ReasoningRequest::Effort(effort);
        let body = build(&model(), &continuity(), &request).expect("build");
        assert_eq!(
            body["generationConfig"]["thinkingConfig"]["thinkingLevel"],
            "HIGH"
        );
    }
}

#[test]
fn thinking_text_is_replayed_verbatim() {
    let part = serde_json::json!({ "text": "why", "thought": true, "thoughtSignature": "sig" });
    let token = continuity().build(&part).expect("token");
    let assistant = Message::new(
        Role::Assistant,
        vec![Part::Reasoning(ReasoningPart {
            visibility: ReasoningVisibility::Full,
            text: "why".to_owned(),
            continuity: Some(token),
        })],
    );
    let request = ModelRequest::new(model(), vec![Message::user("go"), assistant]);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["contents"][1]["parts"][0], part);
}

#[test]
fn a_tool_choice_becomes_a_function_calling_config() {
    let tool = ToolSpec {
        name: ToolName::new("lookup").expect("tool"),
        description: "Look up a value".to_owned(),
        kind: ToolKind::Function,
        parameters: json!({ "type": "object" }),
        declaration: None,
    };
    for (choice, mode) in [
        (ToolChoice::Auto, "AUTO"),
        (ToolChoice::None, "NONE"),
        (ToolChoice::Required, "ANY"),
    ] {
        let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
        request.tools = vec![tool.clone()];
        request.params.tool_choice = Some(choice);
        let body = build(&model(), &continuity(), &request).expect("build");
        assert_eq!(body["toolConfig"]["functionCallingConfig"]["mode"], mode);
    }

    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.tools = vec![tool];
    request.params.tool_choice = Some(ToolChoice::Tool(ToolName::new("lookup").expect("name")));
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(
        body["toolConfig"]["functionCallingConfig"]["allowedFunctionNames"][0],
        "lookup"
    );
}

#[test]
fn disabling_parallel_tool_use_is_not_expressible_here() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.params.disable_parallel_tool_use = Some(true);
    let error = build(&model(), &continuity(), &request).expect_err("no equivalent");
    assert!(matches!(error, Error::Capability { .. }), "{error}");
}

#[test]
fn vendor_extras_are_spliced_into_the_body() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.extensions.insert(
        "google.gemini:safetySettings"
            .parse()
            .expect("extension key"),
        serde_json::json!([
            { "category": "HARM_CATEGORY_HATE_SPEECH", "threshold": "BLOCK_NONE" }
        ]),
    );
    request.extensions.insert(
        "google.gemini:generationConfig.responseModalities"
            .parse()
            .expect("extension key"),
        serde_json::json!(["TEXT", "IMAGE"]),
    );
    request.extensions.insert(
        "openai.responses:metadata".parse().expect("extension key"),
        serde_json::json!({ "trace": "x" }),
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["safetySettings"][0]["threshold"], "BLOCK_NONE");
    assert_eq!(body["generationConfig"]["responseModalities"][1], "IMAGE");
    assert!(body.get("metadata").is_none());
}

#[test]
fn a_vendor_extra_may_not_override_adapter_state() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.extensions.insert(
        "google.gemini:contents".parse().expect("extension key"),
        serde_json::json!([]),
    );
    let error = build(&model(), &continuity(), &request).expect_err("collision");
    assert!(matches!(error, Error::Capability { .. }));
}

#[test]
fn logprobs_turn_on_the_result_and_the_count() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.params.logprobs = Some(4);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["generationConfig"]["responseLogprobs"], true);
    assert_eq!(body["generationConfig"]["logprobs"], 4);
}

#[test]
fn a_zero_count_asks_for_the_chosen_token_only() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.params.logprobs = Some(0);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["generationConfig"]["responseLogprobs"], true);
    assert!(
        body["generationConfig"].get("logprobs").is_none(),
        "a zero count needs no top list"
    );
}

#[test]
fn logprobs_stay_out_of_the_counting_bodies() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.params.logprobs = Some(4);
    let body = build_count(&model(), &continuity(), &request).expect("build");
    assert!(
        body.get("generationConfig").is_none(),
        "a token-counting call sends no sampling parameters"
    );
}
