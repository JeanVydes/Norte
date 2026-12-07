//! The `Responses` request mapping, by domain: the body it builds, the
//! messages it maps, the media it sends, the tools and the vendor extras.
//!
//! They exercise the public surface: `OpenAiResponses::request_body` and
//! `request_body_with_quirks` through the helpers below.

use norte_core::{
    CallId, ContinuityAdapter, Error, ExtensionPart, MediaKind, MediaPart, MediaSource, Message,
    MimeType, ModelId, ModelRef, ModelRequest, Part, ProviderId, ProviderTool,
    ProviderToolCallPart, ProviderToolResultPart, ReasoningEffort, ReasoningPart, ReasoningRequest,
    ReasoningVisibility, Role, SESSION_EXTENSION, ToolCallPart, ToolChoice, ToolKind, ToolName,
    ToolResultPart, ToolSpec, WireFamily,
};
use norte_http::{Quirk, Quirks, WireAdapter};
use norte_openai::responses::OpenAiResponses;
use norte_openai::{OpenAiContinuity, WIRE_RESPONSES};
use serde_json::{Value, json};

/// The body an adapter built for `model()` produces under `quirks`.
fn quirked(quirks: &Quirks, request: &ModelRequest) -> norte_core::Result<Value> {
    <OpenAiResponses as WireAdapter>::new(model()?, profile(&model()?)?, text_capabilities())?
        .request_body_with_quirks(request, quirks)
}

/// The capabilities a Responses adapter is built with in these tests.
fn text_capabilities() -> norte_core::Capabilities {
    norte_core::Capabilities::builder()
        .input(norte_core::Modality::Text)
        .output(norte_core::Modality::Text)
        // The tests exercise every thing the mapping can write: function and
        // provider tools, image/audio/video media, every effort level, logprobs.
        .tool_kind(ToolKind::Function)
        .tool_kind(ToolKind::ProviderExecuted)
        .input(norte_core::Modality::Image)
        .input(norte_core::Modality::Audio)
        .input(norte_core::Modality::Video)
        .input(norte_core::Modality::Document)
        .feature(norte_core::Feature::Logprobs)
        .feature(norte_core::Feature::ForcedToolChoice)
        .reasoning(norte_core::Reasoning {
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

/// The vendor profile a Responses adapter is built with in these tests.
fn profile(model: &ModelRef) -> norte_core::Result<norte_http::VendorProfile> {
    norte_http::VendorProfile::new(
        model.provider.clone(),
        WireFamily::new(WIRE_RESPONSES)?,
        "https://api.openai.com/v1",
    )
}

/// Builds the wire body for one Responses request with no quirks: an adapter
/// whose profile declares none.
fn build(
    model: &ModelRef,
    continuity: &OpenAiContinuity,
    request: &ModelRequest,
) -> norte_core::Result<Value> {
    let _ = continuity;
    let adapter =
        <OpenAiResponses as WireAdapter>::new(model.clone(), profile(model)?, text_capabilities())?;
    adapter.request_body(request)
}

fn model() -> norte_core::Result<ModelRef> {
    Ok(ModelRef::new(
        ProviderId::new("openai")?,
        ModelId::new("gpt-5")?,
    ))
}

fn continuity() -> norte_core::Result<OpenAiContinuity> {
    Ok(OpenAiContinuity::new(
        WireFamily::new(WIRE_RESPONSES)?,
        model()?,
    ))
}

#[test]
fn leading_instructions_become_the_instructions_field() {
    let request = ModelRequest::new(
        model().expect("model"),
        vec![Message::system("be terse"), Message::user("hi")],
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["instructions"], "be terse");
    assert_eq!(body["input"][0]["role"], "user");
    assert_eq!(body["input"][0]["content"][0]["text"], "hi");
    assert_eq!(body["stream"], true);
    assert_eq!(body["store"], false);
}

#[test]
fn a_mid_run_instruction_stays_an_inline_developer_turn() {
    let request = ModelRequest::new(
        model().expect("model"),
        vec![
            Message::user("hello"),
            Message::assistant("hi"),
            Message::developer("be terse"),
            Message::user("continue"),
        ],
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert!(body.get("instructions").is_none());
    let input = body["input"].as_array().expect("input");
    assert_eq!(input[2]["role"], "developer");
    assert_eq!(input[2]["content"][0]["text"], "be terse");
    assert_eq!(input[3]["role"], "user");
}

#[test]
fn cache_boundaries_place_prompt_cache_breakpoints() {
    let mut request = ModelRequest::new(
        model().expect("model"),
        vec![Message::user("one"), Message::user("two")],
    );
    request.cache_boundaries = vec![1];
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(
        body["input"][0]["content"][0]["prompt_cache_breakpoint"]["mode"],
        "explicit"
    );
    assert!(
        body["input"][1]["content"][0]
            .get("prompt_cache_breakpoint")
            .is_none()
    );
}

#[test]
fn unsupported_breakpoint_quirk_keeps_session_cache_key() {
    let mut request = ModelRequest::new(
        model().expect("model"),
        vec![Message::user("one"), Message::user("two")],
    );
    request.cache_boundaries = vec![1, 2];
    request
        .extensions
        .insert(SESSION_EXTENSION, serde_json::json!("session-1"));
    let quirks = [Quirk::NoPromptCacheBreakpoints].into_iter().collect();

    let body = quirked(&quirks, &request).expect("Codex Responses body");

    assert_eq!(body["prompt_cache_key"], "session-1");
    for item in body["input"].as_array().expect("input") {
        for block in item["content"].as_array().expect("content") {
            assert!(block.get("prompt_cache_breakpoint").is_none());
        }
    }
}

#[test]
fn tool_call_and_result_reuse_the_vendor_call_id() {
    let call_id = CallId::new();
    let token = continuity()
        .expect("continuity")
        .build(&serde_json::json!({ "call_id": "call_1", "id": "fc_1" }))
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
    let request = ModelRequest::new(model().expect("model"), vec![assistant, tool]);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["input"][0]["type"], "function_call");
    assert_eq!(body["input"][0]["call_id"], "call_1");
    assert_eq!(body["input"][0]["id"], "fc_1");
    assert_eq!(body["input"][0]["arguments"], "{\"q\":1}");
    assert_eq!(body["input"][1]["type"], "function_call_output");
    assert_eq!(body["input"][1]["call_id"], "call_1");
    assert_eq!(body["input"][1]["output"], "42");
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
        model().expect("model"),
        vec![Message::new(Role::Tool, vec![Part::ToolResult(rendered)])],
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["input"][0]["output"], "rendered text");

    let structured_only = ToolResultPart {
        call_id,
        parts: Vec::new(),
        structured: Some(serde_json::json!({ "answer": 42 })),
        is_error: false,
    };
    let request = ModelRequest::new(
        model().expect("model"),
        vec![Message::new(
            Role::Tool,
            vec![Part::ToolResult(structured_only)],
        )],
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["input"][0]["output"], "{\"answer\":42}");
}

#[test]
fn a_tool_result_carries_media_in_its_output_blocks() {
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
        model().expect("model"),
        vec![Message::new(Role::Tool, vec![Part::ToolResult(result)])],
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    let output = &body["input"][0]["output"];
    assert_eq!(output[0]["type"], "input_text");
    assert_eq!(output[0]["text"], "the chart");
    assert_eq!(output[1]["type"], "input_image");
    assert!(
        output[1]["image_url"]
            .as_str()
            .expect("url")
            .starts_with("data:image/png;base64,")
    );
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
        model().expect("model"),
        vec![Message::new(Role::Tool, vec![Part::ToolResult(result)])],
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    let output = &body["input"][0]["output"];
    assert_eq!(output[0]["type"], "input_text");
    assert_eq!(output[0]["text"], "{\"answer\":42}");
    assert_eq!(output[1]["type"], "input_image");
}

#[test]
fn inline_image_becomes_a_data_url() {
    let media = MediaPart::new(
        MediaKind::Image,
        MediaSource::Inline(vec![1, 2, 3]),
        MimeType::new("image/png").expect("mime"),
    );
    let request = ModelRequest::new(
        model().expect("model"),
        vec![Message::new(Role::User, vec![Part::Media(media)])],
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    let url = body["input"][0]["content"][0]["image_url"]
        .as_str()
        .expect("url");
    assert!(url.starts_with("data:image/png;base64,"));
}

#[test]
fn audio_and_video_travel_as_input_files() {
    let audio = MediaPart::new(
        MediaKind::Audio,
        MediaSource::Inline(vec![1, 2, 3]),
        MimeType::new("audio/wav").expect("mime"),
    );
    let video = MediaPart::new(
        MediaKind::Video,
        MediaSource::Url("https://example.test/a.mp4".to_owned()),
        MimeType::new("video/mp4").expect("mime"),
    );
    let request = ModelRequest::new(
        model().expect("model"),
        vec![Message::new(
            Role::User,
            vec![Part::Media(audio), Part::Media(video)],
        )],
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["input"][0]["content"][0]["type"], "input_file");
    assert_eq!(body["input"][0]["content"][0]["filename"], "upload.wav");
    assert_eq!(body["input"][0]["content"][1]["type"], "input_file");
    assert_eq!(
        body["input"][0]["content"][1]["file_url"],
        "https://example.test/a.mp4"
    );
}

#[test]
fn function_tools_are_flattened() {
    let request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    let mut request = request;
    request.tools = vec![ToolSpec {
        name: ToolName::new("lookup").expect("tool"),
        description: "Look up a value".to_owned(),
        kind: ToolKind::Function,
        parameters: serde_json::json!({ "type": "object" }),
        declaration: None,
    }];
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["tools"][0]["type"], "function");
    assert_eq!(body["tools"][0]["name"], "lookup");
    assert_eq!(body["tools"][0]["strict"], false);
}

#[test]
fn reasoning_item_is_echoed_verbatim() {
    let item = serde_json::json!({
        "type": "reasoning",
        "id": "rs_1",
        "encrypted_content": "abc",
    });
    let token = continuity()
        .expect("continuity")
        .build(&item)
        .expect("token");
    let assistant = Message::new(
        Role::Assistant,
        vec![Part::Reasoning(ReasoningPart {
            visibility: ReasoningVisibility::Redacted,
            text: String::new(),
            continuity: Some(token),
        })],
    );
    let request = ModelRequest::new(
        model().expect("model"),
        vec![assistant, Message::user("again")],
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["input"][0], item);
    assert_eq!(body["input"][1]["content"][0]["text"], "again");
}

#[test]
fn every_reasoning_effort_maps_to_its_wire_name() {
    for (effort, name) in [
        (ReasoningEffort::Minimal, "minimal"),
        (ReasoningEffort::Low, "low"),
        (ReasoningEffort::Medium, "medium"),
        (ReasoningEffort::High, "high"),
        (ReasoningEffort::XHigh, "xhigh"),
        (ReasoningEffort::Max, "max"),
    ] {
        let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
        request.reasoning = ReasoningRequest::Effort(effort);
        let body = build(
            &model().expect("model"),
            &continuity().expect("continuity"),
            &request,
        )
        .expect("build");
        assert_eq!(body["reasoning"]["effort"], name);
    }
}

#[test]
fn provider_tool_items_are_replayed_verbatim() {
    let call = serde_json::json!({
        "type": "web_search_call",
        "id": "ws_1",
        "status": "completed",
        "action": { "type": "search", "query": "rust" },
    });
    let result = serde_json::json!({
        "type": "file_search_call",
        "id": "fs_1",
        "status": "completed",
        "results": [{ "file_id": "f_1", "text": "fast" }],
    });
    let adapter = continuity().expect("continuity");
    let call_id = CallId::new();
    let tool = ProviderTool {
        namespace: "openai".to_owned(),
        name: "web_search".to_owned(),
    };
    let assistant = Message::new(
        Role::Assistant,
        vec![
            Part::ProviderToolCall(ProviderToolCallPart {
                call_id,
                tool: tool.clone(),
                input: call.clone(),
                continuity: Some(adapter.build(&call).expect("call token")),
            }),
            Part::ProviderToolResult(ProviderToolResultPart {
                call_id,
                tool,
                output: result.clone(),
                citations: Vec::new(),
                continuity: Some(adapter.build(&result).expect("result token")),
            }),
        ],
    );
    let request = ModelRequest::new(
        model().expect("model"),
        vec![assistant, Message::user("again")],
    );
    let body = build(&model().expect("model"), &adapter, &request).expect("build");
    assert_eq!(body["input"][0], call);
    assert_eq!(body["input"][1], result);
}

#[test]
fn session_becomes_the_prompt_cache_key() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request
        .extensions
        .insert(SESSION_EXTENSION, serde_json::json!("ses_1"));
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["prompt_cache_key"], "ses_1");
}

#[test]
fn no_prompt_cache_key_quirk_omits_the_key() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request
        .extensions
        .insert(SESSION_EXTENSION, serde_json::json!("ses_1"));
    let quirks: Quirks = [Quirk::NoPromptCacheKey].into_iter().collect();
    let body = quirked(&quirks, &request).expect("build");
    assert!(body.get("prompt_cache_key").is_none());
}

#[test]
fn openai_extension_items_are_replayed_verbatim() {
    let item = serde_json::json!({
        "type": "web_search_call",
        "id": "ws_1",
        "status": "completed",
    });
    let assistant = Message::new(
        Role::Assistant,
        vec![Part::Extension(ExtensionPart {
            namespace: "openai".to_owned(),
            data: item.clone(),
        })],
    );
    let request = ModelRequest::new(model().expect("model"), vec![Message::user("q"), assistant]);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["input"][1], item);
}

#[test]
fn user_message_extensions_are_replayed_verbatim() {
    let item = serde_json::json!({
        "type": "web_search_call",
        "id": "ws_2",
        "status": "completed",
    });
    let user = Message::new(
        Role::User,
        vec![Part::Extension(ExtensionPart {
            namespace: "openai".to_owned(),
            data: item.clone(),
        })],
    );
    let request = ModelRequest::new(model().expect("model"), vec![user]);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["input"][0], item);
}

#[test]
fn a_provider_tool_is_emitted_verbatim() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.tools = vec![ToolSpec {
        name: ToolName::new("web_search").expect("tool"),
        description: "provider tool".to_owned(),
        kind: ToolKind::ProviderExecuted,
        parameters: serde_json::json!({ "type": "object" }),
        declaration: Some(serde_json::json!({ "type": "web_search" })),
    }];
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(
        body["tools"][0],
        serde_json::json!({ "type": "web_search" })
    );
}

#[test]
fn a_provider_tool_without_a_declaration_is_a_typed_error() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.tools = vec![ToolSpec {
        name: ToolName::new("web_search").expect("tool"),
        description: "provider tool".to_owned(),
        kind: ToolKind::ProviderExecuted,
        parameters: serde_json::json!({ "type": "object" }),
        declaration: None,
    }];
    let error = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect_err("error");
    assert!(matches!(error, Error::Capability { .. }));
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
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.tools = vec![tool];
    request.params.tool_choice = Some(ToolChoice::Tool(ToolName::new("lookup").expect("name")));
    request.params.disable_parallel_tool_use = Some(true);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    // Responses tags the function directly, without the nested `function`.
    assert_eq!(
        body["tool_choice"],
        json!({ "type": "function", "name": "lookup" })
    );
    assert_eq!(body["parallel_tool_calls"], false);

    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.params.tool_choice = Some(ToolChoice::Auto);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["tool_choice"], "auto");
}

#[test]
fn vendor_extras_are_spliced_into_the_body() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.extensions.insert(
        "openai.responses:metadata".parse().expect("extension key"),
        serde_json::json!({ "trace": "x" }),
    );
    request.extensions.insert(
        "google.gemini:safetySettings"
            .parse()
            .expect("extension key"),
        serde_json::json!([]),
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["metadata"]["trace"], "x");
    assert!(body.get("safetySettings").is_none());
}

#[test]
fn a_vendor_extra_may_not_override_adapter_state() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.extensions.insert(
        "openai.responses:model".parse().expect("extension key"),
        serde_json::json!("other"),
    );
    let error = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect_err("collision");
    assert!(matches!(error, Error::Capability { .. }));
}

#[test]
fn logprobs_add_the_include_marker_and_the_count() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.params.logprobs = Some(3);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["top_logprobs"], 3);
    assert_eq!(body["include"], json!(["message.output_text.logprobs"]));
}

#[test]
fn logprobs_join_the_reasoning_include_list() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.params.logprobs = Some(0);
    request.reasoning = ReasoningRequest::Effort(ReasoningEffort::Low);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["top_logprobs"], 0);
    assert_eq!(
        body["include"],
        json!([
            "reasoning.encrypted_content",
            "message.output_text.logprobs"
        ])
    );
}

#[test]
fn logprobs_leave_the_request_untouched_when_unset() {
    let request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert!(body.get("top_logprobs").is_none());
    assert!(body.get("include").is_none());
}
