//! The `tool_choice` object of a request.

use norte_core::ToolChoice;
use serde::Serialize;

use super::{Error, ModelRef, Result, ToolSpec};

/// The `tool_choice` of a request: a tagged object, not a string, and the only
/// wire of the four with `disable_parallel_tool_use`.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum ToolChoiceBody {
    Auto {
        #[serde(skip_serializing_if = "Option::is_none")]
        disable_parallel_tool_use: Option<bool>,
    },
    None {
        #[serde(skip_serializing_if = "Option::is_none")]
        disable_parallel_tool_use: Option<bool>,
    },
    Any {
        #[serde(skip_serializing_if = "Option::is_none")]
        disable_parallel_tool_use: Option<bool>,
    },
    Tool {
        name: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        disable_parallel_tool_use: Option<bool>,
    },
}

impl ToolChoiceBody {
    /// The choice for `choice`, with `disable_parallel_tool_use` set when the
    /// request asked for it.
    pub(crate) fn new(
        choice: &ToolChoice,
        name: Option<String>,
        disable_parallel: bool,
    ) -> Option<Self> {
        let parallel = disable_parallel.then_some(true);
        match choice {
            ToolChoice::Auto => Some(Self::Auto {
                disable_parallel_tool_use: parallel,
            }),
            ToolChoice::None => Some(Self::None {
                disable_parallel_tool_use: parallel,
            }),
            ToolChoice::Required => Some(Self::Any {
                disable_parallel_tool_use: parallel,
            }),
            ToolChoice::Tool(_) => Some(Self::Tool {
                name: name?,
                disable_parallel_tool_use: parallel,
            }),
            // A variant a future core adds: the vendor's default is the only
            // honest answer, not a guess at what it meant.
            _ => None,
        }
    }
}

/// The `tool_choice` of a request, in the Messages spelling: a tagged object,
/// not a string, and the only wire of the four with `disable_parallel_tool_use`.
///
/// # Errors
///
/// Returns [`Error::Capability`] when the chosen tool is not among the declared
/// ones: the vendor would reject the body, and a request known to be rejected is
/// refused here instead.
pub(super) fn tool_choice(
    model: &ModelRef,
    tools: &[ToolSpec],
    params: &norte_core::GenerationParams,
) -> Result<Option<ToolChoiceBody>> {
    let Some(choice) = &params.tool_choice else {
        return Ok(None);
    };
    if let ToolChoice::Tool(name) = choice {
        if !tools.iter().any(|tool| tool.name == *name) {
            return Err(Error::Capability {
                model: model.clone(),
                feature: format!("tool choice `{name}` is not a declared tool"),
            });
        }
    }
    let name = match choice {
        ToolChoice::Tool(name) => Some(name.to_string()),
        _ => None,
    };
    Ok(ToolChoiceBody::new(
        choice,
        name,
        params.disable_parallel_tool_use == Some(true),
    ))
}
