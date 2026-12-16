//! One behaviour of the edit executor, with the cases that pin it.

use super::super::*;
use super::shared::*;
use crate::edit::reporting::snippet::shown_line;
use crate::edit::textual::{levenshtein, similarity};

#[tokio::test]
async fn the_rich_declarator_keeps_the_rendered_envelope() {
    let mut registry = norte_core::ToolRegistry::new();
    registry.register_tool(&EditTool::new()).expect("register");
    let name = norte_core::ToolName::new("edit").expect("name");
    let spec = registry.spec(&name).expect("spec");
    assert_eq!(spec.description, <EditTool as ToolMetadata>::DESCRIPTION);

    let path = scratch("envelope").join("main.rs");
    std::fs::write(&path, "let x = 1;\n").expect("seed");
    let example = spec
        .parameters
        .pointer("/properties/edits/examples/0")
        .expect("model-facing edit example");
    let arguments = serde_json::json!({ "path": path, "edits": example });
    let decoded: EditRequest =
        serde_json::from_value(arguments.clone()).expect("native edit arguments");
    assert_eq!(decoded, EditRequest::new(&path, "let x = 1;", "let x = 2;"));
    let output = registry
        .execute(&norte_core::ToolContext::new(), &name, arguments)
        .await
        .expect("execute");
    assert!(!output.is_error);
    assert!(!output.parts.is_empty(), "a completed call reports output");
    assert_eq!(
        std::fs::read_to_string(&path).expect("read"),
        "let x = 2;\n"
    );
}

#[test]
fn the_schema_tells_the_model_that_old_and_new_must_differ() {
    let schema = serde_json::to_string(&schemars::schema_for!(EditRequest)).expect("schema");
    assert!(
        schema.contains("It must differ from the matched text"),
        "{schema}"
    );
    assert!(EditTool::DESCRIPTION.contains("has to differ"));
    assert!(!EditTool::DESCRIPTION.contains("reported as unchanged"));
}

#[test]
fn failure_snippets_render_tabs_as_visible_escape_sequences() {
    assert_eq!(shown_line("\tvalue = 1;"), "\\tvalue = 1;");
    assert_eq!(shown_line("    value = 1;"), "    value = 1;");
}

#[test]
fn the_similarity_is_a_ratio_of_characters() {
    assert!((similarity("abc", "abc") - 1.0).abs() < f64::EPSILON);
    assert_eq!(levenshtein("kitten", "sitting"), 3);
    assert_eq!(levenshtein("añáé", "añáé"), 0);
    assert!((similarity("abc", "abd") - 2.0 / 3.0).abs() < 1e-9);
    assert!((similarity("", "") - 1.0).abs() < f64::EPSILON);
}
