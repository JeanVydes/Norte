//! One aspect of the shell tool, with the cases that pin it.

use super::super::*;

#[tokio::test]
async fn unknown_fields_are_rejected_before_the_tool_runs() {
    let (registry, name) = registered();
    let error = registry
        .execute(
            &ToolContext::new(),
            &name,
            serde_json::json!({
                "script": "true",
                "oops": 1
            }),
        )
        .await
        .expect_err("the request does not parse");
    assert!(error.to_string().contains("oops"), "{error}");
}

#[tokio::test]
async fn unknown_fields_inside_the_script_are_rejected() {
    // The schema is flat now, so the only place an unknown field can hide
    // is beside `script` — which the test above covers. This one keeps the
    // nested form rejected too: an old client sending `command` must fail
    // loudly rather than be silently understood.
    let (registry, name) = registered();
    let error = registry
        .execute(
            &ToolContext::new(),
            &name,
            serde_json::json!({
                "command": { "kind": "program", "program": "true", "oops": 1 }
            }),
        )
        .await
        .expect_err("the nested form is not the schema");
    assert!(
        error.to_string().contains("command") || error.to_string().contains("oops"),
        "the nested form is refused: {error}"
    );
}

#[tokio::test]
async fn the_rich_declarator_keeps_the_rendered_envelope() {
    let (registry, name) = registered();
    let spec = registry.spec(&name).expect("spec");
    assert_eq!(
        spec.description,
        <ShellTool as norte_core::ToolMetadata>::DESCRIPTION
    );

    let output = registry
        .execute(
            &ToolContext::new(),
            &name,
            serde_json::json!({
                "script": "echo hi"
            }),
        )
        .await
        .expect("execute");
    assert!(!output.is_error);
    assert!(!output.parts.is_empty(), "a completed call reports output");
    assert!(output.structured.is_some());
}

fn registered() -> (norte_core::ToolRegistry, norte_core::ToolName) {
    let mut registry = norte_core::ToolRegistry::new();
    registry
        .register_tool(&ShellTool::new())
        .expect("register command");
    let name = norte_core::ToolName::new("shell").expect("name");
    (registry, name)
}
