//! What the four host tools put on the wire.
//!
//! The argument schema is read by a model, not by a Rust reader. The `///`
//! comments in `norte-tools` are for whoever maintains the executor; the
//! text a model receives is authored with `#[schemars(description = ..)]` and
//! `#[schemars(example = ..)]` (FR-TOOL-6). These tests hold the two audiences
//! apart: an internal requirement code, or an unresolved rustdoc link (it
//! survives as a code span), never reaches the wire.

use norte_core::{ToolRegistry, ToolSpec};
use norte_tools::{EditTool, ReadTool, ShellTool, WriteTool};

use norte_core::Error;

fn specs() -> Result<Vec<ToolSpec>, Error> {
    let mut registry = ToolRegistry::new();
    registry.register_tool(&ReadTool::new())?;
    registry.register_tool(&WriteTool::new())?;
    registry.register_tool(&EditTool::new())?;
    registry.register_tool(&ShellTool::new())?;
    Ok(registry.specs())
}

fn spec<'a>(specs: &'a [ToolSpec], name: &str) -> Result<&'a ToolSpec, String> {
    specs
        .iter()
        .find(|spec| spec.name.to_string() == name)
        .ok_or_else(|| format!("{name} is not registered"))
}

/// Every `description` in the document, at any depth.
fn descriptions(value: &serde_json::Value, found: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, child) in map {
                if key == "description" {
                    if let Some(text) = child.as_str() {
                        found.push(text.to_owned());
                    }
                }
                descriptions(child, found);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                descriptions(item, found);
            }
        }
        _ => {}
    }
}

#[test]
fn the_model_never_reads_developer_prose() -> Result<(), String> {
    let specs = specs().map_err(|error| error.to_string())?;
    for spec in &specs {
        let mut found = Vec::new();
        descriptions(&spec.parameters, &mut found);
        assert!(
            !found.is_empty(),
            "{}: the arguments reach the model without a word",
            spec.name
        );
        for text in found.into_iter().chain([spec.description.clone()]) {
            assert!(
                !text.contains("FR-"),
                "{}: an internal requirement code reached the model: {text}",
                spec.name
            );
            assert!(
                !text.contains('`'),
                "{}: an unresolved rustdoc link reached the model: {text}",
                spec.name
            );
        }
    }
    Ok(())
}

#[test]
fn the_shell_tool_is_flat_so_the_model_cannot_forget_a_tag() -> Result<(), String> {
    // One flat object, so a model cannot omit a tag or nest it wrong.
    let specs = specs().map_err(|error| error.to_string())?;
    let parameters = &spec(&specs, "shell")?.parameters;
    assert!(
        parameters.pointer("/properties/script").is_some(),
        "script is a top-level property: {parameters}"
    );
    assert!(
        parameters.pointer("/properties/shell").is_some(),
        "shell is a top-level property: {parameters}"
    );
    assert!(
        parameters.pointer("/properties/command").is_none(),
        "there is no nested command object: {parameters}"
    );
    assert!(
        parameters.get("oneOf").is_none() && parameters.get("allOf").is_none(),
        "no variant list to guess from: {parameters}"
    );
    // Two shapes that are objects, where the field name alone does not say so.
    let lines = spec(&specs, "read")?
        .parameters
        .pointer("/properties/lines/examples")
        .ok_or("a line range carries an example")?;
    assert!(lines.is_array());
    let edits = spec(&specs, "edit")?
        .parameters
        .pointer("/properties/edits/examples")
        .ok_or("an edit carries an example")?;
    assert!(edits.is_array());
    Ok(())
}
