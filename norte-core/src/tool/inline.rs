//! Flattening a JSON Schema so a tool's declaration is self-contained.

use super::{Error, Result, Value};

/// Expands a schemars document into a self-contained one.
///
/// Every local `$ref` is replaced by the definition it points at and the
/// definition block is dropped, so a model that does not resolve references
/// still sees the whole shape — the failure mode is a model sending a string
/// where the object belongs. Keywords sitting next to a `$ref` (a `default`,
/// say) are kept.
///
/// A reference that cannot be inlined — an unknown name, or a type that is
/// recursive and therefore infinite — is left alone, and then the definition
/// block stays so the document remains valid.
pub(super) fn inline_schema(schema: &Value) -> Result<Value> {
    if !schema.is_object() && !schema.is_boolean() {
        return Err(Error::InvalidInput(
            "tool schema must be an object or boolean".into(),
        ));
    }
    let mut expanded = expand_refs(schema, schema, &mut Vec::new());
    if !has_ref(&expanded) {
        if let Some(object) = expanded.as_object_mut() {
            object.remove("$defs");
            object.remove("definitions");
        }
    }
    Ok(expanded)
}

/// Recursively replaces a local reference with the definition it points at,
/// keeping any sibling keywords. `open` holds the references currently being
/// expanded, which is how a recursive type terminates instead of looping
/// forever.
fn expand_refs(value: &Value, root: &Value, open: &mut Vec<String>) -> Value {
    match value {
        Value::Object(object) => {
            if let Some(reference) = object.get("$ref").and_then(Value::as_str) {
                if !open.iter().any(|entry| entry == reference) {
                    if let Some(target) = lookup(root, reference) {
                        open.push(reference.to_owned());
                        let mut resolved = expand_refs(target, root, open);
                        open.pop();
                        if let Some(fields) = resolved.as_object_mut() {
                            for (key, sibling) in object {
                                if key != "$ref" {
                                    fields.insert(key.clone(), expand_refs(sibling, root, open));
                                }
                            }
                        }
                        return resolved;
                    }
                }
            }
            Value::Object(
                object
                    .iter()
                    .map(|(key, item)| (key.clone(), expand_refs(item, root, open)))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| expand_refs(item, root, open))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Resolves a local reference such as `#/$defs/CommandLine` against the
/// document. Both spellings of the definition block are honoured: `$defs`, what
/// schemars emits, and `definitions`, what a draft-07 document such as an MCP
/// server's input schema may publish. Anything else (a remote reference, `#`
/// itself) resolves to nothing and is left alone.
fn lookup<'a>(root: &'a Value, reference: &str) -> Option<&'a Value> {
    let (block, name) = reference
        .strip_prefix("#/$defs/")
        .map(|name| ("$defs", name))
        .or_else(|| {
            reference
                .strip_prefix("#/definitions/")
                .map(|name| ("definitions", name))
        })?;
    root.get(block)?.get(name)
}

/// Whether any `$ref` survived expansion.
pub(super) fn has_ref(value: &Value) -> bool {
    match value {
        Value::Object(object) => object.contains_key("$ref") || object.values().any(has_ref),
        Value::Array(items) => items.iter().any(has_ref),
        _ => false,
    }
}

#[cfg(test)]
#[path = "../../tests/unit/tool/schema_tests.rs"]
mod tests;
