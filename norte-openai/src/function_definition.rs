//! Fields shared by Chat's nested function definition and Responses' flat one.
use norte_core::ToolSpec;
use serde::Serialize;
use serde_json::Value;

/// What a function tool is: its name, what it does and its argument schema.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct FunctionDefinition {
    pub name: String,
    pub description: String,
    pub parameters: Value,
    pub strict: bool,
}

impl From<&ToolSpec> for FunctionDefinition {
    fn from(tool: &ToolSpec) -> Self {
        Self {
            name: tool.name.as_str().to_owned(),
            description: tool.description.clone(),
            parameters: tool.parameters.clone(),
            strict: false,
        }
    }
}
