//! Flattening a JSON Schema so a tool's declaration is self-contained.

#[cfg(feature = "runtime")]
use super::inline::inline_schema;
#[cfg(feature = "runtime")]
use super::{Debug, Error, ModelRef, Result, ToolContext, ToolKind, ToolName, ToolOutput, Value};
#[cfg(not(feature = "runtime"))]
use super::{Debug, Error, ModelRef, Result, ToolKind, ToolName, Value};
use serde::de::DeserializeOwned;

#[cfg(feature = "schema")]
mod typed;
#[cfg(feature = "schema")]
pub use typed::*;

/// Everything the engine and adapters need to know about one tool.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ToolSpec {
    /// The tool's name.
    pub name: ToolName,
    /// The text the model reads.
    pub description: String,
    /// How the tool reaches the model.
    pub kind: ToolKind,
    /// The argument schema, self-contained: local references are already
    /// resolved, so a model that does not follow `$ref` sees the whole shape.
    pub parameters: Value,
    /// The provider-side declaration of a tool the host does not execute (a
    /// built-in such as `web_search`), re-emitted verbatim on the wire (Section
    /// 12). [`Option::None`] for a host-executed function tool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declaration: Option<Value>,
}

impl ToolSpec {
    /// The provider declaration to re-emit on the wire, or a typed capability
    /// error when the host did not supply one (Section 12: never a silent
    /// omission).
    ///
    /// # Errors
    ///
    /// Returns [`Error::Capability`] when `declaration` is [`Option::None`].
    pub fn provider_declaration(&self, model: &ModelRef, wire: &str) -> Result<&Value> {
        self.declaration.as_ref().ok_or_else(|| Error::Capability {
            model: model.clone(),
            feature: format!(
                "tool `{}` ({:?}) has no provider declaration on the {wire} wire",
                self.name.as_str(),
                self.kind
            ),
        })
    }
}

impl ToolSpec {
    /// Strict argument parsing, used by hand-written [`AnyFunction`] impls.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidToolArguments`] when the value does not match the
    /// declared argument type.
    pub fn parse<A: DeserializeOwned>(&self, arguments: &Value) -> Result<A> {
        serde_json::from_value(arguments.clone()).map_err(|error| Error::InvalidToolArguments {
            tool: self.name.clone(),
            reason: error.to_string(),
        })
    }
}

/// The erased view the registry and the engine use. Tool authors normally never
/// implement this: declarations generated using the schema feature implement it.
#[cfg(feature = "runtime")]
#[async_trait::async_trait]
pub trait AnyFunction: Send + Sync + Debug {
    /// The name the model calls.
    fn name(&self) -> &str;

    /// The text the model reads.
    fn description(&self) -> &str;

    /// The schema generated from the argument type.
    fn parameters_schema(&self) -> &Value;

    /// How the tool reaches the model.
    fn kind(&self) -> ToolKind {
        ToolKind::Function
    }

    /// The provider-side declaration of a tool this host does not execute (a
    /// built-in such as `web_search`), re-emitted verbatim on the wire (Section
    /// 12). [`Option::None`] for a host-executed function tool.
    fn declaration(&self) -> Option<Value> {
        None
    }

    /// Runs the tool against raw JSON arguments.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidToolArguments`] on bad arguments and whatever the
    /// tool body returns.
    async fn execute(&self, context: &ToolContext, arguments: &Value) -> Result<ToolOutput>;

    /// Derives the registry-facing spec from the declaration.
    ///
    /// # Errors
    ///
    /// Returns an error when the tool name is invalid or the schema cannot be
    /// serialized.
    fn spec(&self) -> Result<ToolSpec> {
        Ok(ToolSpec {
            name: ToolName::new(self.name())?,
            description: self.description().to_owned(),
            kind: self.kind(),
            parameters: inline_schema(self.parameters_schema())?,
            declaration: self.declaration(),
        })
    }
}
