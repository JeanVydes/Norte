//! The tools a request declares, and how the model may choose among them.
//!
//! This wire expresses only function tools, so any other kind is a typed error
//! rather than a silently dropped declaration; a forced choice that names a
//! tool the request never declared is refused here, before the vendor sees a
//! body it would reject.

use norte_core::{Error, ModelRef, Result, ToolChoice, ToolSpec};
use norte_http::{Quirk, Quirks, ToolArgumentsFormat};
use serde_json::Value;

use super::super::types::{ForcedFunction, FunctionDefinition, FunctionKind, FunctionName};
use super::super::types::{
    JsonSchema, Mode, ResponseFormat, ResponseFormatKind, Tool, ToolChoice as WireToolChoice,
};

/// Wraps the function tools for the wire.
///
/// # Errors
///
/// Returns [`Error::Capability`] for a tool kind this wire cannot express, so a
/// non-function tool is never silently dropped.
pub(super) fn build(model: &ModelRef, tools: &[ToolSpec]) -> Result<Vec<Tool>> {
    let mut out = Vec::with_capacity(tools.len());
    for tool in tools {
        if !matches!(tool.kind, norte_core::ToolKind::Function) {
            return Err(Error::Capability {
                model: model.clone(),
                feature: format!("tool kind {:?} on the chat completions wire", tool.kind),
            });
        }
        out.push(Tool {
            kind: super::super::types::ToolKind::Function,
            function: FunctionDefinition {
                name: tool.name.as_str().to_owned(),
                description: tool.description.clone(),
                parameters: tool.parameters.clone(),
                strict: false,
            },
        });
    }
    Ok(out)
}

/// The `tool_choice` of a request, in the `Chat Completions` spelling: a string
/// for the three modes and a tagged function object to force one tool.
///
/// # Errors
///
/// Returns [`Error::Capability`] when a tool is forced but no tool was declared,
/// or when the chosen tool is not among them: the vendor would reject the body,
/// and a request known to be rejected is refused here instead.
pub(super) fn choice(
    model: &ModelRef,
    tools: &[ToolSpec],
    params: &norte_core::GenerationParams,
) -> Result<Option<WireToolChoice>> {
    let Some(choice) = &params.tool_choice else {
        return Ok(None);
    };
    let refuse = |feature: String| Error::Capability {
        model: model.clone(),
        feature,
    };
    Ok(Some(match choice {
        ToolChoice::Auto => WireToolChoice::Mode(Mode::Auto),
        ToolChoice::None => WireToolChoice::Mode(Mode::None),
        ToolChoice::Required => WireToolChoice::Mode(Mode::Required),
        ToolChoice::Tool(name) => {
            if !tools.iter().any(|tool| tool.name == *name) {
                return Err(refuse(format!(
                    "tool choice `{name}` is not a declared tool"
                )));
            }
            WireToolChoice::Function(ForcedFunction {
                kind: FunctionKind::Function,
                function: FunctionName {
                    name: name.as_str().to_owned(),
                },
            })
        }
        // A variant a future core adds: the vendor's default is the only
        // honest answer, not a guess at what it meant.
        _ => return Ok(None),
    }))
}

/// The `arguments` of a tool call, in the shape this wire takes.
///
/// The reference wire takes a `JSON` string, which the model fills in token by
/// token; a wire that takes a `JSON` object says so with
/// [`Quirk::ToolCallArgumentsFormat`], and then the parsed document is sent
/// whole instead of its text. A call whose arguments are not an object stays a
/// string: the vendor would reject a non-object where it expects one.
pub(super) fn arguments(quirks: &Quirks, arguments: &Value) -> Value {
    let wants_object = quirks.iter().any(|quirk| {
        matches!(
            quirk,
            Quirk::ToolCallArgumentsFormat(ToolArgumentsFormat::JsonObject)
        )
    });
    if wants_object && arguments.is_object() {
        return arguments.clone();
    }
    Value::String(arguments.to_string())
}

/// The `response_format` of a structured request.
pub(super) fn response_format(schema: Option<&Value>) -> Option<ResponseFormat> {
    let schema = schema.cloned()?;
    Some(ResponseFormat {
        kind: ResponseFormatKind::JsonSchema,
        json_schema: JsonSchema {
            name: "output".to_owned(),
            schema,
            strict: true,
        },
    })
}
