//! Inlining a `$ref` document, and the cases that must not lose data.
//!
//! The failure mode is a model that does not resolve references: it sees a
//! `$ref` and guesses the shape. The inliner replaces each local reference with
//! the definition, keeps the keywords next to it, and leaves a recursive one
//! alone so the document stays valid.

use super::*;
use schemars::JsonSchema;
use serde_json::json;

#[derive(Debug, JsonSchema, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct NestedArgs {
    mode: u32,
}

#[test]
fn the_wire_schema_is_self_contained() {
    // Schemars emits `$defs` plus `$ref` for a nested type. Models that do
    // not follow references then guess the shape and send nonsense, so the
    // declaration must reach the wire already expanded.
    let schema = schemars::schema_for!(NestedArgs);
    let rendered = serde_json::to_string(&inline_schema(&schema).expect("inline")).expect("bytes");
    assert!(!rendered.contains("$ref"), "references must be inlined");
    assert!(!rendered.contains("$defs"), "definitions must be dropped");
    assert!(
        rendered.contains("\"mode\""),
        "the inlined definition must carry its content"
    );
}

#[test]
fn a_draft_seven_definition_block_is_inlined_too() {
    let schema: Schema = serde_json::from_value(json!({
        "type": "object",
        "properties": {
            "line": { "$ref": "#/definitions/Line", "description": "the line" }
        },
        "required": ["line"],
        "definitions": {
            "Line": {
                "type": "object",
                "properties": { "program": { "type": "string" } },
                "required": ["program"]
            }
        }
    }))
    .expect("schema");
    let rendered = inline_schema(&schema).expect("inline");
    let text = serde_json::to_string(&rendered).expect("bytes");
    assert!(!text.contains("$ref"), "references must be inlined: {text}");
    assert!(!text.contains("definitions"), "the block must be dropped");
    assert_eq!(
        rendered["properties"]["line"]["properties"]["program"]["type"],
        json!("string")
    );
    assert_eq!(
        rendered["properties"]["line"]["description"],
        json!("the line"),
        "a keyword next to the reference must survive"
    );
}

#[test]
fn a_recursive_schema_stays_valid() {
    let schema: Schema = serde_json::from_value(json!({
        "type": "object",
        "properties": { "next": { "$ref": "#/$defs/Node" } },
        "$defs": {
            "Node": {
                "type": "object",
                "properties": { "next": { "$ref": "#/$defs/Node" } }
            }
        }
    }))
    .expect("schema");
    let rendered = inline_schema(&schema).expect("inline");
    assert!(has_ref(&rendered), "a cycle cannot be inlined");
    assert!(
        rendered.get("$defs").is_some(),
        "the block must stay when a reference survives"
    );
}
