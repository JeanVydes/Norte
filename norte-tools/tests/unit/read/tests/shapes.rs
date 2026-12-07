//! One aspect of a read, with the cases that pin it.

use super::super::*;
use super::shared::*;
use crate::read::emit::decimals;

#[tokio::test]
async fn the_rendered_result_reads_like_a_grep() {
    let directory = scratch("render");
    let path = seed(&directory, "log.txt", "a\nneedle 7\nb\nc\nd\ne\nneedle 9\n");

    let mut request = matching(&path, r"needle (\d+)");
    request.context = Some(1);
    let text = rendered(ReadTool::new(), request).await;

    assert!(
        text.starts_with("read "),
        "the header names the file: {text}"
    );
    assert!(text.contains("    2: needle 7"), "{text}");
    assert!(text.contains("    7: needle 9"), "{text}");
    assert!(text.contains("    1- a"), "context is marked apart: {text}");
    assert!(text.contains("    3- b"), "{text}");
    assert!(text.contains("--"), "blocks are separated: {text}");
    assert!(text.contains("groups: 1=7"), "{text}");
    assert!(text.contains("groups: 1=9"), "{text}");
}

#[tokio::test]
async fn the_rich_declarator_keeps_the_rendered_envelope() {
    let mut registry = norte_core::ToolRegistry::new();
    registry.register_tool(&ReadTool::new()).expect("register");
    let name = norte_core::ToolName::new("read").expect("name");
    let spec = registry.spec(&name).expect("spec");
    assert_eq!(spec.description, <ReadTool as ToolMetadata>::DESCRIPTION);

    let directory = scratch("envelope");
    let path = seed(&directory, "notes.txt", "first\nsecond\nthird\n");
    let output = registry
        .execute(
            &norte_core::ToolContext::new(),
            &name,
            serde_json::json!({
                "path": path,
                "lines": { "start": 2, "end": 3 }
            }),
        )
        .await
        .expect("execute");
    assert!(!output.is_error);
    let text = output.parts[0].as_text().expect("text");
    assert!(text.contains("    2: second"), "{text}");
    assert!(text.contains("    3: third"), "{text}");
}

#[tokio::test]
async fn unknown_arguments_are_rejected_before_the_body_runs() {
    let mut registry = norte_core::ToolRegistry::new();
    registry.register_tool(&ReadTool::new()).expect("register");
    let name = norte_core::ToolName::new("read").expect("name");
    let error = registry
        .execute(
            &norte_core::ToolContext::new(),
            &name,
            serde_json::json!({
                "path": "ignored.txt",
                "mode": "append"
            }),
        )
        .await
        .expect_err("unknown field (FR-TOOL-2)");
    assert!(matches!(error, Error::InvalidToolArguments { .. }));
}

#[test]
fn a_line_number_column_grows_with_the_number() {
    assert_eq!(decimals(1), 1);
    assert_eq!(decimals(9), 1);
    assert_eq!(decimals(10), 2);
    assert_eq!(decimals(2000), 4);
    assert_eq!(decimals(100_000), 6);
}

#[test]
fn the_default_limits_are_the_documented_ones() {
    let limits = ReadLimits::default();
    assert_eq!(limits.max_file_bytes, 16 * 1024 * 1024);
    assert_eq!(limits.max_output_bytes, 64 * 1024);
    assert_eq!(limits.max_lines, 2000);
    assert_eq!(limits.max_matches, 200);
    assert_eq!(limits.max_line_width, 500);
}
