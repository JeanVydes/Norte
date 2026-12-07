use super::*;
use crate::FnDeclarator;
use schemars::JsonSchema;
use serde_json::json;

#[derive(Debug, JsonSchema, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Mode {
    Fast { retries: u32 },
    Slow,
}

#[derive(Debug, JsonSchema, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct NestedArgs {
    mode: Mode,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct NestedOutput {
    ok: bool,
}

#[norte_core::tool(name = "nested", description = "Nested arguments")]
#[derive(Debug)]
struct Nested;

#[async_trait::async_trait]
impl FnExecutor<NestedArgs, NestedOutput> for Nested {
    async fn call(&self, _args: NestedArgs) -> Result<NestedOutput> {
        Ok(NestedOutput { ok: true })
    }
}
#[test]
fn the_wire_schema_is_self_contained() {
    // Schemars emits `$defs` plus `$ref` for a nested type. Models that do
    // not follow references then guess the shape and send nonsense, so the
    // declaration must reach the wire already expanded.
    let declaration: FunctionDeclaration<NestedArgs, NestedOutput> = Nested.declare();
    let function: Arc<dyn AnyFunction> = declaration.into();
    let spec = function.spec().expect("spec");
    let rendered = serde_json::to_string(&spec.parameters).expect("bytes");
    assert!(!rendered.contains("$ref"), "references must be inlined");
    assert!(!rendered.contains("$defs"), "definitions must be dropped");
    assert!(
        rendered.contains("\"retries\""),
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
