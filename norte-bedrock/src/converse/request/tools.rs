//! The tools a request declares, and how a call and its result are written.
//!
//! The schema travels whole: `Converse` takes it under `inputSchema.json`, so
//! `required`, `additionalProperties` and `$ref` are the host's, not this
//! crate's to prune. A call is named by the vendor's id (recovered from its
//! continuity token), and a result by the same id, so the two always pair.

use norte_core::{
    Error, ModelRef, Part, Result, ToolChoice as Neutral, ToolKind, ToolResultPart, ToolSpec,
};

use super::super::types::messages::ContentBlock;
use super::super::types::tools::{
    AnyToolChoice, AutoToolChoice, InputSchema, NamedToolChoice, Tool, ToolChoice, ToolConfig,
    ToolResult, ToolResultContent, ToolResultStatus, ToolSpec as WireToolSpec, ToolSpecMember,
    ToolUse,
};
use super::calls::{CallIndex, vendor_call};

/// The `toolConfig` of `request`, or `None` when it declares no tools.
///
/// # Errors
///
/// Returns a capability error for a non-function tool with no provider
/// declaration, and an input error for a choice that needs a tool when none is
/// declared.
pub(super) fn tool_config(
    model: &ModelRef,
    tools: &[ToolSpec],
    choice: Option<&Neutral>,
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
    let declared = tools
        .iter()
        .map(|tool| wire_tool(model, tool))
        .collect::<Result<Vec<_>>>()?;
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
/// `None` has no member of its own in this union: the vendor's default, the
/// model deciding, is the only honest answer, and the tools themselves are
/// still sent so nothing the host declared is dropped. A variant a future core
/// adds gets the same default rather than a guess at its meaning.
fn wire_choice(choice: &Neutral) -> ToolChoice {
    match choice {
        Neutral::Required => ToolChoice::Any(AnyToolChoice {}),
        Neutral::Tool(name) => ToolChoice::Tool(NamedToolChoice {
            name: name.to_string(),
        }),
        Neutral::Auto | Neutral::None | _ => ToolChoice::Auto(AutoToolChoice {}),
    }
}

/// One tool call of an assistant turn, named by the vendor's id.
pub(super) fn tool_use(calls: &CallIndex, call: &norte_core::ToolCallPart) -> ContentBlock {
    ContentBlock::tool_use(ToolUse {
        id: vendor_call(calls, call.call_id),
        name: call.name.to_string(),
        input: call.arguments.clone(),
    })
}

/// One tool result of a user turn, named by the id of the call it answers.
///
/// # Errors
///
/// Returns a capability error for media in the result, which this wire's
/// `toolResult` cannot carry.
pub(super) fn tool_result(
    model: &ModelRef,
    calls: &CallIndex,
    result: &ToolResultPart,
    accepts_status: bool,
) -> Result<ContentBlock> {
    let mut content = Vec::new();
    let mut carries_text = false;
    for part in &result.parts {
        match part {
            Part::Text(text) => {
                carries_text = true;
                content.push(ToolResultContent::Text(text.text.clone()));
            }
            Part::Refusal(refusal) => {
                carries_text = true;
                content.push(ToolResultContent::Text(refusal.text.clone()));
            }
            Part::Media(_) => {
                return Err(Error::Capability {
                    model: model.clone(),
                    feature: "media in a tool result on the converse wire".to_owned(),
                });
            }
            _ => {}
        }
    }
    // Text is authoritative: the host renders what the model reads, so the
    // structured value only answers for a result with no text at all.
    if !carries_text {
        if let Some(structured) = &result.structured {
            content.push(ToolResultContent::Json(structured.clone()));
        }
    }
    if content.is_empty() {
        content.push(ToolResultContent::Text(String::new()));
    }
    let status = match (accepts_status, result.is_error) {
        (true, true) => Some(ToolResultStatus::Error),
        (true, false) => Some(ToolResultStatus::Success),
        (false, _) => None,
    };
    Ok(ContentBlock::tool_result(ToolResult {
        id: vendor_call(calls, result.call_id),
        content,
        status,
    }))
}
