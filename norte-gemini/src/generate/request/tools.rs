//! The `tools` and `toolConfig` of a request.

use norte_core::{Error, ModelRef, Result, ToolChoice, ToolKind, ToolSpec};

use super::schema::gemini_schema;
use super::types::{
    FunctionCallingConfig, FunctionCallingMode, FunctionDeclaration, FunctionDeclarations, Tool,
    ToolConfig,
};

/// Builds the `tools` array entries: one `functionDeclarations` entry for the
/// host-executed functions plus one entry per provider tool.
///
/// # Errors
///
/// Returns [`Error::Capability`] for a provider tool whose declaration the host
/// omitted, so a non-function tool is never silently dropped (Section 12
/// preamble).
pub(super) fn build_tools(model: &ModelRef, tools: &[ToolSpec]) -> Result<Vec<Tool>> {
    let mut declarations = Vec::new();
    let mut provider = Vec::new();
    for tool in tools {
        if matches!(tool.kind, ToolKind::Function) {
            declarations.push(FunctionDeclaration {
                name: tool.name.as_str().to_owned(),
                description: tool.description.clone(),
                parameters: gemini_schema(&tool.parameters),
            });
        } else {
            provider.push(Tool::Vendor(
                tool.provider_declaration(model, "generateContent")?.clone(),
            ));
        }
    }
    let mut out = Vec::new();
    if !declarations.is_empty() {
        out.push(Tool::Functions(FunctionDeclarations {
            function_declarations: declarations,
        }));
    }
    out.extend(provider);
    Ok(out)
}

/// The `toolConfig` of a request: Gemini spells a tool choice as a function
/// calling mode, with the allowed names beside it.
///
/// `disable_parallel_tool_use` has no Gemini equivalent, so asking for it is a
/// capability error rather than a silently ignored field.
///
/// # Errors
///
/// Returns [`Error::Capability`] when the chosen tool is not among the declared
/// ones, or when the request asks to disable parallel tool use.
pub(super) fn tool_config(
    model: &ModelRef,
    tools: &[ToolSpec],
    params: &norte_core::GenerationParams,
) -> Result<Option<ToolConfig>> {
    if params.disable_parallel_tool_use == Some(true) {
        return Err(Error::Capability {
            model: model.clone(),
            feature: "disabling parallel tool use on the generateContent wire".to_owned(),
        });
    }
    let Some(choice) = &params.tool_choice else {
        return Ok(None);
    };
    let (mode, allowed) = match choice {
        ToolChoice::Auto => (FunctionCallingMode::Auto, Vec::new()),
        ToolChoice::None => (FunctionCallingMode::None, Vec::new()),
        ToolChoice::Required => (FunctionCallingMode::Any, Vec::new()),
        ToolChoice::Tool(name) => {
            if !tools.iter().any(|tool| tool.name == *name) {
                return Err(Error::Capability {
                    model: model.clone(),
                    feature: format!("tool choice `{name}` is not a declared tool"),
                });
            }
            (FunctionCallingMode::Any, vec![name.to_string()])
        }
        // A variant a future core adds: the vendor's default is the only
        // honest answer, not a guess at what it meant.
        _ => return Ok(None),
    };
    Ok(Some(ToolConfig {
        function_calling_config: FunctionCallingConfig {
            mode,
            allowed_function_names: allowed,
        },
    }))
}
