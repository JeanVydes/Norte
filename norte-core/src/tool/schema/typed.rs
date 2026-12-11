//! Declarations derived from a Rust argument type.

use std::sync::Arc;

use schemars::Schema;
use serde::Serialize;

use super::{
    AnyFunction, Debug, DeserializeOwned, Error, Result, ToolContext, ToolName, ToolOutput, Value,
};
use crate::tool::{FnExecutor, ToolArgs};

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

    fn parameters_schema(&self) -> &Value {
        self.parameters.as_value()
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

    fn parameters_schema(&self) -> &Value {
        self.parameters.as_value()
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
