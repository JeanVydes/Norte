//! Flattening a JSON Schema so a tool's declaration is self-contained.

use super::inline::inline_schema;
use super::{
    Arc, Debug, DeserializeOwned, Error, FnExecutor, ModelRef, Result, Schema, Serialize, ToolArgs,
    ToolContext, ToolKind, ToolName, ToolOutput, Value,
};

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

/// A typed tool registration: name, description, generated schema and the
/// executor that runs it.
#[derive(Clone)]
pub struct FunctionDeclaration<A, R>
where
    A: ToolArgs,
    R: Serialize + Send + Sync,
{
    /// The name the model calls.
    pub name: &'static str,
    /// The text the model reads.
    pub description: &'static str,
    /// The schema generated from the argument type.
    pub parameters: Schema,
    /// The code that runs.
    pub executor: Arc<dyn FnExecutor<A, R>>,
}

impl<A, R> FunctionDeclaration<A, R>
where
    A: ToolArgs + DeserializeOwned + Debug + 'static,
    R: Serialize + Send + Sync + 'static,
{
    /// A declaration for `name`, described by `description`, running
    /// `executor`.
    #[must_use]
    pub fn new(
        name: &'static str,
        description: &'static str,
        executor: Arc<dyn FnExecutor<A, R>>,
    ) -> Self {
        Self {
            name,
            description,
            parameters: schemars::schema_for!(A),
            executor,
        }
    }
}

impl<A, R> Debug for FunctionDeclaration<A, R>
where
    A: ToolArgs,
    R: Serialize + Send + Sync,
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FunctionDeclaration")
            .field("name", &self.name)
            .field("description", &self.description)
            .finish_non_exhaustive()
    }
}

/// A typed tool that returns the rich [`ToolOutput`] envelope directly, for
/// tools that need media parts, an error flag or truncation metadata.
///
/// Ordinary tools use [`FunctionDeclaration`]; this is the same typed shape with
/// a richer result.
#[derive(Clone)]
pub struct ToolDeclaration<A>
where
    A: ToolArgs,
{
    /// The name the model calls.
    pub name: &'static str,
    /// The text the model reads.
    pub description: &'static str,
    /// The schema generated from the argument type.
    pub parameters: Schema,
    /// The code that runs.
    pub executor: Arc<dyn FnExecutor<A, ToolOutput>>,
}

impl<A> ToolDeclaration<A>
where
    A: ToolArgs + DeserializeOwned + Debug + 'static,
{
    /// A declaration for `name`, described by `description`, running
    /// `executor`.
    #[must_use]
    pub fn new(
        name: &'static str,
        description: &'static str,
        executor: Arc<dyn FnExecutor<A, ToolOutput>>,
    ) -> Self {
        Self {
            name,
            description,
            parameters: schemars::schema_for!(A),
            executor,
        }
    }
}

impl<A> Debug for ToolDeclaration<A>
where
    A: ToolArgs,
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolDeclaration")
            .field("name", &self.name)
            .field("description", &self.description)
            .finish_non_exhaustive()
    }
}

/// The erased view the registry and the engine use. Tool authors normally never
/// implement this: a [`FunctionDeclaration`] or [`ToolDeclaration`] does.
#[async_trait::async_trait]
pub trait AnyFunction: Send + Sync + Debug {
    /// The name the model calls.
    fn name(&self) -> &str;

    /// The text the model reads.
    fn description(&self) -> &str;

    /// The schema generated from the argument type.
    fn parameters_schema(&self) -> &Schema;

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

#[async_trait::async_trait]
impl<A, R> AnyFunction for FunctionDeclaration<A, R>
where
    A: DeserializeOwned + Debug + ToolArgs + 'static,
    R: Serialize + Send + Sync + 'static,
{
    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &str {
        self.description
    }

    fn parameters_schema(&self) -> &Schema {
        &self.parameters
    }

    async fn execute(&self, context: &ToolContext, arguments: &Value) -> Result<ToolOutput> {
        let tool = ToolName::new(self.name)?;
        let concrete: A = serde_json::from_value(arguments.clone()).map_err(|error| {
            Error::InvalidToolArguments {
                tool: tool.clone(),
                reason: error.to_string(),
            }
        })?;
        let result = self.executor.call_with_context(context, concrete).await?;
        Ok(ToolOutput::json(serde_json::to_value(result)?))
    }
}

impl<A, R> From<FunctionDeclaration<A, R>> for Arc<dyn AnyFunction>
where
    A: DeserializeOwned + Debug + ToolArgs + 'static,
    R: Serialize + Send + Sync + 'static,
{
    fn from(declaration: FunctionDeclaration<A, R>) -> Self {
        Arc::new(declaration)
    }
}

#[async_trait::async_trait]
impl<A> AnyFunction for ToolDeclaration<A>
where
    A: DeserializeOwned + Debug + ToolArgs + 'static,
{
    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &str {
        self.description
    }

    fn parameters_schema(&self) -> &Schema {
        &self.parameters
    }

    async fn execute(&self, context: &ToolContext, arguments: &Value) -> Result<ToolOutput> {
        let tool = ToolName::new(self.name)?;
        let concrete: A = serde_json::from_value(arguments.clone()).map_err(|error| {
            Error::InvalidToolArguments {
                tool: tool.clone(),
                reason: error.to_string(),
            }
        })?;
        self.executor.call_with_context(context, concrete).await
    }
}

impl<A> From<ToolDeclaration<A>> for Arc<dyn AnyFunction>
where
    A: DeserializeOwned + Debug + ToolArgs + 'static,
{
    fn from(declaration: ToolDeclaration<A>) -> Self {
        Arc::new(declaration)
    }
}
