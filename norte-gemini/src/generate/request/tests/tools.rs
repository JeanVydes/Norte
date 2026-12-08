//! Tests for the `tools` and `toolConfig` a request writes.

use super::super::*;
use super::fixtures::{continuity, model};
use norte_core::{ToolChoice, ToolKind, ToolName, ToolSpec};
use serde_json::json;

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
