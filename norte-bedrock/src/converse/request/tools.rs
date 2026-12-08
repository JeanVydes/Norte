//! The tool declarations of a request and the choice among them.
//!
//! `Converse` takes a function tool's schema whole, under `inputSchema.json`,
//! so it is sent as the host declared it: no field is dropped without a policy
//! that says why. A tool that is not a function has no `toolSpec` shape here; its
//! provider declaration is re-emitted verbatim when the host supplied one, and
//! refused otherwise.

use norte_core::{Error, ModelRef, Result, ToolChoice as Neutral, ToolKind, ToolSpec};

use super::super::types::tools::{
    AnyToolChoice, AutoToolChoice, InputSchema, NamedToolChoice, Tool, ToolChoice, ToolConfig,
    ToolSpec as WireToolSpec, ToolSpecMember,
};

/// The `toolConfig` of `request`, or `None` when it declares no tools.
///
/// # Errors
///
/// Returns a capability error for a non-function tool with no provider
/// declaration.
pub(super) fn tool_config(
    model: &ModelRef,
    tools: &[ToolSpec],
    choice: Option<&Neutral>,
    parallel: Option<bool>,
) -> Result<Option<ToolConfig>> {
    if tools.is_empty() {
        // No tools: the wire has no field, and there is nothing to choose
        // among. A choice that needs one is refused, never sent about tools
        // that are not there; the core already refuses it, and a body built
        // without the core must not send it either.
        return match choice {
            Some(Neutral::Required | Neutral::Tool(_)) => Err(Error::InvalidInput(
                "bedrock: a tool choice needs at least one declared tool".to_owned(),
            )),
            _ => Ok(None),
        };
    }
    let mut declared = Vec::with_capacity(tools.len());
    for tool in tools {
        declared.push(wire_tool(model, tool)?);
    }
    let _ = parallel;
    Ok(Some(ToolConfig {
        tools: declared,
        tool_choice: choice.map(wire_choice),
    }))
}

fn wire_tool(model: &ModelRef, tool: &ToolSpec) -> Result<Tool> {
    if !matches!(tool.kind, ToolKind::Function) {
        // A provider tool is sent as its own declaration, kept verbatim: the
        // wire has no shape for it, and the host's is the only true one.
        let declaration = tool.provider_declaration(model, "converse")?;
        return Ok(Tool::Provider(declaration.clone()));
    }
    Ok(Tool::Spec(ToolSpecMember {
        tool_spec: WireToolSpec {
            name: tool.name.to_string(),
            description: (!tool.description.is_empty()).then(|| tool.description.clone()),
            input_schema: InputSchema {
                json: tool.parameters.clone(),
            },
        },
    }))
}

/// The wire's choice for a neutral one.
///
/// `None` and a variant a future core adds have no member of their own in this
/// union: the vendor's default, the model deciding, is the only honest answer,
/// and the tools themselves are still sent so nothing the host declared is
/// dropped.
fn wire_choice(choice: &Neutral) -> ToolChoice {
    match choice {
        Neutral::Required => ToolChoice::Any(AnyToolChoice {}),
        Neutral::Tool(name) => ToolChoice::Tool(NamedToolChoice {
            name: name.to_string(),
        }),
        // `Auto`, `None` and a variant a future core adds: the model decides.
        // `None` has no member of its own in this union, and the vendor's
        // default is the only honest answer for a choice with no field.
        _ => ToolChoice::Auto(AutoToolChoice {}),
    }
}
